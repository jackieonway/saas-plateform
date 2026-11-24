use super::*;
use crate::extractors::CurrentUser;
use saas_platform_backend::membership_relations::Target;
use serde_json::{json, Value};
use sqlx::{Postgres, Transaction};

pub(crate) async fn binding_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
) -> Result<EmployeeBinding, AppError> {
    let row: Option<(Uuid,i64,i64,DateTime<Utc>)> = sqlx::query_as("SELECT membership_id,identity_version,account_version,expires_at FROM platform_sessions WHERE id=$1 AND user_id=$2 AND tenant_id=$3 AND organization_id=$4 AND member_type='EMPLOYEE' AND platform_session_active(id)")
        .bind(actor.session_id).bind(actor.user_id).bind(actor.tenant_id).bind(actor.org_id).fetch_optional(&mut **tx).await.map_err(|_|AppError::Unavailable)?;
    let (member, identity_version, account_version, credential_expires) =
        row.ok_or_else(|| AppError::unauthorized("当前员工会话已失效"))?;
    Ok(EmployeeBinding {
        user: actor.user_id,
        tenant: actor.tenant_id,
        organization: actor.org_id,
        member,
        identity_version,
        account_version,
        session: actor.session_id,
        credential_expires,
    })
}

pub(crate) async fn load_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    principal: Principal,
    app: Uuid,
    capabilities: &Value,
) -> Result<Evaluation, AppError> {
    let Principal::Employee(binding) = principal else {
        return Err(AppError::forbidden("主体使用独立授权合同"));
    };
    let snapshot = store::load_on(tx.as_mut(), binding, app, false).await?;
    evaluate(snapshot, binding, app, capabilities, Utc::now())
}

pub(crate) async fn load_functions_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    principal: Principal,
    app: Uuid,
) -> Result<Evaluation, AppError> {
    let Principal::Employee(binding) = principal else {
        return Err(AppError::forbidden("主体使用独立授权合同"));
    };
    let mut snapshot = store::load_on(tx.as_mut(), binding, app, false).await?;
    snapshot.sources.clear();
    snapshot.restrictions.clear();
    evaluate(snapshot, binding, app, &json!({}), Utc::now())
}

/// Called only behind a proven administrative or resource credential boundary.
/// The target identity is read independently; it never borrows an actor's session.
pub(crate) async fn load_subject_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    target: Target,
    app: Uuid,
    capabilities: &Value,
    overlay: &Option<Value>,
    deadline: DateTime<Utc>,
) -> Result<Evaluation, AppError> {
    let row: Option<(Uuid,i64,i64)>=sqlx::query_as("SELECT m.user_id,m.identity_version,u.session_version FROM memberships m JOIN users u ON u.id=m.user_id JOIN organizations o ON o.id=m.organization_id WHERE m.id=$1 AND m.organization_id=$2 AND o.tenant_id=$3 AND m.member_type='EMPLOYEE' AND m.status='ENABLED' AND u.status='ENABLED'")
        .bind(target.membership_id).bind(target.organization_id).bind(target.tenant_id).fetch_optional(&mut **tx).await.map_err(|_|AppError::Unavailable)?;
    let (user, identity_version, account_version) =
        row.ok_or_else(|| AppError::not_found("有效目标成员不存在"))?;
    let binding = EmployeeBinding {
        user,
        tenant: target.tenant_id,
        organization: target.organization_id,
        member: target.membership_id,
        identity_version,
        account_version,
        session: Uuid::nil(),
        credential_expires: deadline,
    };
    let mut snapshot = store::load_on(tx.as_mut(), binding, app, true).await?;
    if let Some(config) = overlay {
        let functions = config["functionExclusions"]
            .as_array()
            .ok_or(AppError::Unavailable)?;
        for f in &mut snapshot.functions {
            f.excluded = functions
                .iter()
                .any(|v| v["applicationId"] == json!(app) && v["permissionId"] == json!(f.id));
        }
        snapshot.restrictions = config["dataRestrictions"]
            .as_array()
            .ok_or(AppError::Unavailable)?
            .iter()
            .filter(|v| v["applicationId"] == json!(app))
            .map(|v| {
                Ok(Restriction {
                    resource: v["resource"].as_str().ok_or(AppError::Unavailable)?.into(),
                    action: v["action"].as_str().ok_or(AppError::Unavailable)?.into(),
                    disabled: v["disabled"].as_bool().ok_or(AppError::Unavailable)?,
                    retain: serde_json::from_value(v["retain"].clone())
                        .map_err(|_| AppError::Unavailable)?,
                    exclude: serde_json::from_value(v["exclude"].clone())
                        .map_err(|_| AppError::Unavailable)?,
                })
            })
            .collect::<Result<Vec<_>, AppError>>()?;
    }
    evaluate(snapshot, binding, app, capabilities, Utc::now())
}

pub(crate) async fn native_filter_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
    member: &str,
    org: &str,
    action: &str,
) -> Result<(String, Evaluation), AppError> {
    let binding = binding_in_tx(tx, actor).await?;
    let app = sqlx::query_scalar("SELECT id FROM applications WHERE code='system'")
        .fetch_one(&mut **tx)
        .await
        .map_err(|_| AppError::Unavailable)?;
    let result = load_in_tx(tx, Principal::Employee(binding), app, &json!({})).await?;
    Ok((result.member_filter_sql(member, org, action)?, result))
}

fn sql_ids(ids: &BTreeSet<Uuid>) -> String {
    if ids.is_empty() {
        "ARRAY[]::uuid[]".into()
    } else {
        format!(
            "ARRAY[{}]::uuid[]",
            ids.iter()
                .map(|id| format!("'{id}'"))
                .collect::<Vec<_>>()
                .join(",")
        )
    }
}
impl Predicate {
    fn sql(&self, member: &str, org: &str) -> String {
        let groups=self.0.iter().filter(|g|!g.is_empty()).map(|group|{
            let terms=group.iter().map(|a|match a {
                Atom::Organizations(ids)=>format!("{org}.id=ANY({})",sql_ids(ids)),
                Atom::SelfMember(id)=>format!("{member}.member_type='EMPLOYEE' AND {member}.id='{id}'::uuid"),
                Atom::Departments(ids)=>format!("{member}.member_type='EMPLOYEE' AND EXISTS(SELECT 1 FROM membership_departments pd WHERE pd.membership_id={member}.id AND pd.organization_id={member}.organization_id AND pd.department_id IS NOT NULL AND pd.status='ENABLED' AND pd.valid_from<=statement_timestamp() AND (pd.valid_until IS NULL OR pd.valid_until>statement_timestamp()) AND department_chain_enabled(pd.department_id) AND pd.department_id=ANY({}))",sql_ids(ids)),
            }).map(|t|format!("({t})")).collect::<Vec<_>>().join(" AND ");
            format!("({terms})")
        }).collect::<Vec<_>>();
        if groups.is_empty() {
            "false".into()
        } else {
            format!("({})", groups.join(" OR "))
        }
    }
}

pub(super) fn resource_rule_scope(rule: &model::Rule) -> Result<&'static str, AppError> {
    if rule.allow.any_of.is_empty() {
        return Ok("DENY");
    }
    let mut scope = "DENY";
    for group in &rule.allow.any_of {
        if group.all_of.len() != 1 {
            return Err(AppError::Unavailable);
        }
        match &group.all_of[0] {
            Condition::OrganizationRelation {
                relation: OrganizationRelation::Current,
            } => {
                if scope == "DENY" {
                    scope = "ORG";
                }
            }
            Condition::OrganizationRelation {
                relation: OrganizationRelation::Subtree | OrganizationRelation::Tenant,
            } => scope = "ORG_SUBTREE",
            _ => return Err(AppError::Unavailable),
        }
    }
    Ok(scope)
}

impl Evaluation {
    pub(crate) async fn revalidate_native(
        &self,
        state: &crate::state::AppState,
    ) -> Result<(), AppError> {
        let snapshot = store::load(&state.pool, self.binding, self.application).await?;
        let current = evaluate(
            snapshot,
            self.binding,
            self.application,
            &json!({}),
            Utc::now(),
        )?;
        if !self.fresh(Utc::now()) || !current.fresh(Utc::now()) || current.version != self.version
        {
            return Err(AppError::Unavailable);
        }
        Ok(())
    }
    pub(crate) fn member_filter_sql(
        &self,
        member: &str,
        org: &str,
        action: &str,
    ) -> Result<String, AppError> {
        if !matches!(action, "read" | "detail") {
            return Err(AppError::Unavailable);
        }
        if !self.fresh(Utc::now()) {
            return Err(AppError::Unavailable);
        }
        if ![member, org]
            .iter()
            .all(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'))
        {
            return Err(AppError::Unavailable);
        }
        let types = [
            ("EMPLOYEE", "employee-member", "system:user"),
            ("CUSTOMER", "customer-member", "system:customer"),
        ]
        .into_iter()
        .filter(|(_, _, f)| self.function(f))
        .map(|(kind, res, _)| {
            format!(
                "({member}.member_type='{kind}' AND {})",
                self.data_sql(res, action, member, org)
            )
        })
        .collect::<Vec<_>>();
        Ok(format!(
            "({org}.tenant_id='{}'::uuid AND {org}.id=ANY({}) AND ({}))",
            self.binding.tenant,
            sql_ids(&self.ceiling),
            if types.is_empty() {
                "false".into()
            } else {
                types.join(" OR ")
            }
        ))
    }
    fn data_sql(&self, res: &str, action: &str, member: &str, org: &str) -> String {
        let Some(d) = self.data.get(res).and_then(|a| a.get(action)) else {
            return "false".into();
        };
        if d.disabled || d.sources.is_empty() {
            return "false".into();
        }
        let base = d
            .sources
            .iter()
            .map(|s| s.predicate.sql(member, org))
            .collect::<Vec<_>>()
            .join(" OR ");
        format!(
            "(({base}) AND ({}) AND NOT ({}))",
            d.retain
                .as_ref()
                .map(|p| p.sql(member, org))
                .unwrap_or("true".into()),
            d.exclude
                .as_ref()
                .map(|p| p.sql(member, org))
                .unwrap_or("false".into())
        )
    }
    pub(crate) fn resource_grants(
        &self,
        now: DateTime<Utc>,
    ) -> Result<Vec<(String, String, String)>, AppError> {
        if !self.fresh(now) {
            return Err(AppError::Unavailable);
        }
        let mut result = Vec::new();
        for (resource, actions) in &self.data {
            for (action, d) in actions {
                if d.disabled || d.sources.is_empty() {
                    continue;
                }
                let function = if self.native {
                    match resource.as_str() {
                        "employee-member" => "system:user".to_owned(),
                        "customer-member" => "system:customer".to_owned(),
                        "notification" if action == "publish" => "notification:publish".to_owned(),
                        _ => return Err(AppError::Unavailable),
                    }
                } else {
                    format!("{resource}:{action}")
                };
                if !self.function(&function) {
                    continue;
                }
                if d.retain.is_some() || d.exclude.is_some() {
                    return Err(AppError::Unavailable);
                }
                let mut scope = "DENY";
                for s in &d.sources {
                    match resource_rule_scope(&s.rule)? {
                        "ORG_SUBTREE" => scope = "ORG_SUBTREE",
                        "ORG" => {
                            if scope == "DENY" {
                                scope = "ORG";
                            }
                        }
                        _ => {}
                    }
                }
                if scope != "DENY" {
                    result.push((resource.clone(), action.clone(), scope.into()));
                }
            }
        }
        if result.len() > 128 || self.ceiling.len() > 10000 {
            return Err(AppError::Unavailable);
        }
        Ok(result)
    }
    pub(crate) fn explanation(&self) -> Result<Value, AppError> {
        if !self.fresh(Utc::now()) {
            return Err(AppError::Unavailable);
        }
        Ok(
            json!({"contractVersion":"platform-effective-authorization/1","applicationId":self.application,"target":{"tenantId":self.binding.tenant,"organizationId":self.binding.organization,"membershipId":self.binding.member},"version":self.version,"expiresAt":self.expires_at,"functions":self.functions,"hardBoundary":self.ceiling,"resources":self.data}),
        )
    }
    /// Conservative structural implication. An unproved change is treated as
    /// expansion and must pass the full management/delegation boundary.
    pub(crate) fn is_data_subset_of(&self, previous: &Self) -> bool {
        self.data.iter().all(|(resource, actions)| {
            actions.iter().all(|(action, d)| {
                let function = match resource.as_str() {
                    "employee-member" => "system:user",
                    "customer-member" => "system:customer",
                    "notification" if action == "publish" => "notification:publish",
                    _ => return false,
                };
                if !self.function(function) || d.disabled || d.sources.is_empty() {
                    return true;
                }
                let Some(old) = previous.data.get(resource).and_then(|a| a.get(action)) else {
                    return false;
                };
                if !previous.function(function) || old.disabled {
                    return false;
                }
                let same_sources = json!(&d.sources) == json!(&old.sources);
                same_sources
                    && (old.retain.is_none() || old.retain == d.retain)
                    && (d.exclude == old.exclude || old.exclude.is_none())
                    && self.ceiling.is_subset(&previous.ceiling)
            })
        })
    }
}
