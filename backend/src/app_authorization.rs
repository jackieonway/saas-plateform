//! Request-local authorization context use case; SQL is confined to store.
mod store;
use chrono::Utc;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::app_token;
use crate::authorization;
use crate::error::AppError;
use crate::extractors::bearer_token;
use crate::public_contract::{
    AppAuthorizationContext, ContextContractVersion, MicroApplication, MicroDataGrant,
    MicroDataScope, MicroMenuItem, MicroOrganization, MicroRole, MicroTenant, MicroUser,
    OptionalNullable,
};
use crate::state::AppState;
use crate::util::{hash, jwt};

use axum::http::HeaderMap;
use saas_platform_backend::snapshot::{self, Revision, Snapshot, SnapshotError};
use sha2::{Digest, Sha256};

pub(crate) struct RequestContext {
    pub(crate) context: Value,
    pub(crate) revision: Revision,
    pub(crate) binding: app_token::AppTokenInfo,
}

fn revision(
    data: &store::ContextRows,
    binding: &app_token::AppTokenInfo,
) -> Result<Revision, AppError> {
    let bytes = serde_json::to_vec(&(data, binding)).map_err(anyhow::Error::from)?;
    Ok(Revision(Sha256::digest(bytes).into()))
}

async fn read(
    state: &AppState,
    app_code: &str,
    token: &str,
    caller: Option<Uuid>,
) -> Result<Snapshot<RequestContext>, AppError> {
    let claims = jwt::verify_internal(
        token,
        &state.config.jwt_secret,
        jwt::InternalUse::AppSession,
        Some(app_code),
    )
    .map_err(|_| AppError::unauthorized("应用令牌无效或已过期"))?;
    let binding = app_token::inspect_authorized(state, token, &claims)
        .await?
        .ok_or_else(|| AppError::unauthorized("应用令牌无效或未获授权"))?;
    if let Some(caller) = caller {
        if !saas_platform_backend::authorization_policy::application_binding(
            caller,
            binding.application_id,
            app_code,
            &binding.audience,
        ) {
            return Err(AppError::unauthorized("应用令牌与机密客户端不匹配"));
        }
    } else if binding.audience != app_code {
        return Err(AppError::forbidden("应用受众不匹配"));
    }
    if binding.member_type != "EMPLOYEE" {
        return Err(AppError::forbidden("当前应用授权入口仅允许员工身份"));
    }
    let capabilities =
        serde_json::to_value(&state.config.data_grant_policy).map_err(|_| AppError::Unavailable)?;
    let data = store::load(
        &state.pool,
        &binding,
        &state.config.application_environment,
        &capabilities,
    )
    .await?;
    let version = revision(&data, &binding)?;
    let context = render(binding.clone(), data)?;
    Ok(Snapshot {
        value: RequestContext {
            context,
            revision: version,
            binding,
        },
        revision: version,
    })
}

// This is a new, independent statement snapshot, not a check inside the old RR
// transaction. No long positive cache and no serialization point for auth writes.
async fn fresh(
    state: &AppState,
    app_code: &str,
    token: &str,
    caller: Option<Uuid>,
) -> Result<Snapshot<RequestContext>, AppError> {
    let result = read(state, app_code, token, caller).await?;
    let claims = jwt::verify_internal(
        token,
        &state.config.jwt_secret,
        jwt::InternalUse::AppSession,
        Some(app_code),
    )
    .map_err(|_| AppError::unauthorized("应用令牌无效或已过期"))?;
    let binding = app_token::inspect_authorized(state, token, &claims)
        .await?
        .ok_or_else(|| AppError::unauthorized("应用令牌已在上下文计算期间撤销"))?;
    if binding != result.value.binding {
        return Err(AppError::unauthorized("应用令牌身份已改变"));
    }
    Ok(result)
}

pub(crate) async fn request_context(
    state: &AppState,
    app_code: &str,
    headers: &HeaderMap,
) -> Result<RequestContext, AppError> {
    let token = bearer_token(headers)?;
    request_context_bound(state, app_code, &token, None).await
}

pub(crate) async fn request_context_bound(
    state: &AppState,
    app_code: &str,
    token: &str,
    caller: Option<Uuid>,
) -> Result<RequestContext, AppError> {
    let timer = crate::observability::stages().timer(match app_code {
        "work-orders" => operational_telemetry::Stage::ContextWorkOrders,
        "stores" => operational_telemetry::Stage::ContextStores,
        _ => operational_telemetry::Stage::ContextOther,
    });
    let result = request_context_bound_inner(state, app_code, token, caller).await;
    timer.finish(crate::observability::outcome(&result));
    result
}

async fn request_context_bound_inner(
    state: &AppState,
    app_code: &str,
    token: &str,
    caller: Option<Uuid>,
) -> Result<RequestContext, AppError> {
    if token.is_empty() || token.len() > 8185 || token.chars().any(char::is_whitespace) {
        return Err(AppError::unauthorized("应用令牌无效"));
    }
    let _permit = state
        .app_authorization_slots
        .try_acquire()
        .map_err(|_| AppError::Unavailable)?;
    tokio::time::timeout(
        std::time::Duration::from_millis(state.config.app_authorization_timeout_ms),
        snapshot::consistent(
            || read(state, app_code, token, caller),
            || async { Ok(fresh(state, app_code, token, caller).await?.revision) },
        ),
    )
    .await
    .map_err(|_| AppError::Unavailable)?
    .map_err(|error| match error {
        SnapshotError::Store(error) => error,
        SnapshotError::Changed => AppError::Unavailable,
    })
}

pub(crate) async fn current_context(
    state: &AppState,
    app_code: &str,
    headers: &HeaderMap,
) -> Result<Value, AppError> {
    Ok(request_context(state, app_code, headers).await?.context)
}

/// Reuse the request's projection, but never skip a fresh token/revocation check.
/// A changed projection is returned for the member-use-case's complete policy
/// reevaluation; an equal hash is only an internal change detector.
pub(crate) async fn revalidate_context(
    state: &AppState,
    app_code: &str,
    headers: &HeaderMap,
    expected: Revision,
) -> Result<Option<Value>, AppError> {
    let token = bearer_token(headers)?;
    let _permit = state
        .app_authorization_slots
        .try_acquire()
        .map_err(|_| AppError::Unavailable)?;
    let latest = tokio::time::timeout(
        std::time::Duration::from_millis(state.config.app_authorization_timeout_ms),
        fresh(state, app_code, &token, None),
    )
    .await
    .map_err(|_| AppError::Unavailable)??;
    Ok((latest.revision != expected).then_some(latest.value.context))
}

fn render(binding: app_token::AppTokenInfo, data: store::ContextRows) -> Result<Value, AppError> {
    if binding.member_type != "EMPLOYEE" {
        return Err(AppError::forbidden("客户身份不能消费员工角色和数据授权"));
    }
    let store::ContextRows {
        business_expires_at,
        identity,
        menu_rows,
        roles,
        grants,
        subtree,
        can_manage_platform,
        runtime,
        permissions,
        authorization_version,
    } = data;
    let data_grants: Vec<MicroDataGrant> = grants
        .into_iter()
        .map(|(resource, action, scope)| {
            let org_ids: Vec<Uuid> = match scope.as_str() {
                "ORG" => vec![binding.organization_id],
                "ORG_SUBTREE" => subtree.clone(),
                _ => return Err(anyhow::anyhow!("PUBLIC_CONTRACT_INVALID")),
            };
            let scope = match scope.as_str() {
                "ORG" => MicroDataScope::Org,
                "ORG_SUBTREE" => MicroDataScope::OrgSubtree,
                _ => return Err(anyhow::anyhow!("PUBLIC_CONTRACT_INVALID")),
            };
            Ok(MicroDataGrant {
                resource,
                action,
                scope,
                subject_user_id: binding.user_id.to_string(),
                tenant_id: binding.tenant_id.to_string(),
                organization_ids: org_ids.into_iter().map(|id| id.to_string()).collect(),
            })
        })
        .collect::<Result<_, anyhow::Error>>()?;

    // 哈希输入使用平铺、按 id 排序的菜单，避免树节点构建顺序影响版本。
    let mut version_menus = menu_rows.clone();
    version_menus.sort_by_key(|menu| menu["id"].as_str().unwrap_or_default().to_owned());
    let version_input = json!({
        "user": binding.user_id, "tenant": binding.tenant_id,
        "organization": binding.organization_id, "application": binding.application_id,
        "membership": binding.membership_id, "memberType":binding.member_type,
        "identityVersion":binding.identity_version.to_string(), "accountVersion":binding.account_version.to_string(),
        "identity": identity, "roles": roles, "permissions": permissions,
        "authorizationVersion": authorization_version,
        "menus": version_menus, "dataGrants": data_grants,
        "organizationScopeIds": if can_manage_platform { None } else { Some(&subtree) },
    });
    let version = hash::sha256_hex(&version_input.to_string());
    let expires_at = std::cmp::min(
        binding.expires_at,
        Utc::now() + chrono::Duration::seconds(30),
    );
    let expires_at = business_expires_at.map_or(expires_at, |end| end.min(expires_at));
    if expires_at <= Utc::now() {
        return Err(AppError::unauthorized("应用业务范围已过期"));
    }
    let context = AppAuthorizationContext {
        contract_version: ContextContractVersion::V1Dot0,
        context_version: version,
        expires_at: expires_at.to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true),
        app_code: binding.audience,
        application: MicroApplication {
            id: binding.application_id.to_string(),
            name: identity.6,
            runtime_mode: Some(
                serde_json::from_value(json!(runtime.0)).map_err(anyhow::Error::from)?,
            ),
            entry_type: Some(
                serde_json::from_value(json!(runtime.1)).map_err(anyhow::Error::from)?,
            ),
            entry_url: Some(runtime.2),
            deployment_version: runtime
                .3
                .map_or(OptionalNullable::Null, OptionalNullable::Value),
            entry_version_id: runtime.4.map_or(OptionalNullable::Null, |id| {
                OptionalNullable::Value(id.to_string())
            }),
        },
        user: MicroUser {
            id: binding.user_id.to_string(),
            username: identity.0,
            display_name: identity.1,
        },
        tenant: MicroTenant {
            id: binding.tenant_id.to_string(),
            code: identity.2,
            name: identity.3,
        },
        organization: MicroOrganization {
            id: binding.organization_id.to_string(),
            name: identity.4,
            path: identity.5,
        },
        roles: roles
            .into_iter()
            .map(|(id, name, code)| MicroRole {
                id: id.to_string(),
                name,
                code,
            })
            .collect(),
        permissions,
        data_grants,
        organization_scope_ids: if can_manage_platform {
            OptionalNullable::Null
        } else {
            OptionalNullable::Value(subtree.into_iter().map(|id| id.to_string()).collect())
        },
        menus: authorization::menu_tree(menu_rows)
            .into_iter()
            .map(serde_json::from_value)
            .collect::<Result<Vec<MicroMenuItem>, _>>()
            .map_err(anyhow::Error::from)?,
    };
    context.validate().map_err(anyhow::Error::from)?;
    Ok(serde_json::to_value(context).map_err(anyhow::Error::from)?)
}

pub(crate) async fn external_context(
    state: &AppState,
    proof: &crate::resource_authority::Proof,
    resource: &crate::resource_authority::Resource,
) -> Result<RequestContext, AppError> {
    let binding = crate::resource_authority::user_binding(state, proof, resource).await?;
    local_resource_context(state, binding, false).await
}

pub(crate) async fn local_resource_context(
    state: &AppState,
    binding: app_token::AppTokenInfo,
    platform_session: bool,
) -> Result<RequestContext, AppError> {
    let capabilities =
        serde_json::to_value(&state.config.data_grant_policy).map_err(|_| AppError::Unavailable)?;
    let data = if platform_session {
        store::load(
            &state.pool,
            &binding,
            &state.config.application_environment,
            &capabilities,
        )
        .await?
    } else {
        store::load_resource(
            &state.pool,
            &binding,
            &state.config.application_environment,
            &capabilities,
        )
        .await?
    };
    let revision = revision(&data, &binding)?;
    let context = render(binding.clone(), data)?;
    Ok(RequestContext {
        context,
        revision,
        binding,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires owned phase03 PostgreSQL cluster"]
    async fn phase09_resource_adapter_projects_canonical_sources_and_capabilities(
    ) -> anyhow::Result<()> {
        use crate::membership_relation_management::tests as owned;
        use anyhow::ensure;
        let db = owned::Database::create().await?;
        let result = async {
            let f = owned::fixture(&db.pool).await?;
            let app: Uuid = sqlx::query_scalar("SELECT id FROM applications WHERE code='system'").fetch_one(&db.pool).await?;
            owned::native_source(&db.pool, f.members[0], app, json!({"anyOf":[{"allOf":[{"type":"ORGANIZATION_RELATION","relation":"CURRENT_ORG_SUBTREE"}]}]})).await?;
            // Reuse the isolated directory as a fixed external consumer, with
            // no legacy grant or fabricated platform session.
            sqlx::query("UPDATE applications SET code='phase09-external',entry_url='https://example.invalid/app' WHERE id=$1").bind(app).execute(&db.pool).await?;
            sqlx::query("UPDATE menus SET permission='employee-member:read' WHERE application_id=$1 AND permission='system:user'").bind(app).execute(&db.pool).await?;
            let permission = Uuid::now_v7();
            sqlx::query("INSERT INTO application_permissions(id,application_id,code,kind) VALUES($1,$2,'employee-member:read','OPERATION')").bind(permission).bind(app).execute(&db.pool).await?;
            let mut config = (*f.state.config).clone();
            config.data_grant_policy = crate::data_grants::policy::Policy::from_json(&json!({"applications":[{"applicationId":app,"capabilities":[{"resource":"employee-member","action":"read","scopes":["ORG","ORG_SUBTREE"]}]}],"managementScopes":[]}).to_string())?;
            let mut state = f.state.clone();
            state.config = std::sync::Arc::new(config.clone());
            let (identity, account):(i64,i64)=sqlx::query_as("SELECT m.identity_version,u.session_version FROM memberships m JOIN users u ON u.id=m.user_id WHERE m.id=$1").bind(f.members[0]).fetch_one(&db.pool).await?;
            let binding = app_token::AppTokenInfo {
                user_id:f.users[0],client_id:"owned-resource-client".into(),tenant_id:f.tenant,organization_id:f.org,
                application_id:app,audience:"phase09-external".into(),jti:Uuid::now_v7(),scope:"employee-member:read".into(),
                expires_at:Utc::now()+chrono::Duration::minutes(5),session_id:Uuid::now_v7(),membership_id:f.members[0],
                member_type:"EMPLOYEE".into(),identity_version:identity,account_version:account,
            };
            let first = local_resource_context(&state,binding.clone(),false).await?;
            let next = local_resource_context(&state,binding.clone(),false).await?;
            ensure!(first.revision == next.revision, "subject revisions must be stable between statements");
            let grants = first.context["dataGrants"].as_array().unwrap();
            ensure!(grants.len()==1 && grants[0]["scope"]=="ORG_SUBTREE");
            ensure!(grants[0]["organizationIds"].as_array().unwrap().len()==2);
            ensure!(first.context["permissions"]==json!(["employee-member:read"]));
            // Capability shrink invalidates a previously published subtree.
            config.data_grant_policy = crate::data_grants::policy::Policy::from_json(&json!({"applications":[{"applicationId":app,"capabilities":[{"resource":"employee-member","action":"read","scopes":["ORG"]}]}],"managementScopes":[]}).to_string())?;
            state.config=std::sync::Arc::new(config);
            ensure!(matches!(local_resource_context(&state,binding.clone(),false).await,Err(AppError::Unavailable)));
            state.config=f.state.config.clone();
            let mut wrong=binding.clone();wrong.account_version+=1;
            ensure!(local_resource_context(&state,wrong,false).await.is_err());
            let mut expired=binding.clone();expired.expires_at=Utc::now()-chrono::Duration::seconds(1);
            ensure!(local_resource_context(&state,expired,false).await.is_err());
            // Restore capabilities and prove a canonical exclusion removes
            // both function and grant without consulting legacy roles.
            let mut config=(*f.state.config).clone();
            config.data_grant_policy=crate::data_grants::policy::Policy::from_json(&json!({"applications":[{"applicationId":app,"capabilities":[{"resource":"employee-member","action":"read","scopes":["ORG_SUBTREE"]}]}],"managementScopes":[]}).to_string())?;
            state.config=std::sync::Arc::new(config);
            sqlx::query("INSERT INTO membership_customizations(membership_id,organization_id) VALUES($1,$2)").bind(f.members[0]).bind(f.org).execute(&db.pool).await?;
            sqlx::query("INSERT INTO membership_function_exclusions(membership_id,application_id,permission_id) VALUES($1,$2,$3)").bind(f.members[0]).bind(app).bind(permission).execute(&db.pool).await?;
            let excluded=local_resource_context(&state,binding,false).await?;
            ensure!(excluded.context["permissions"]==json!([]) && excluded.context["dataGrants"]==json!([]));
            ensure!(excluded.revision!=first.revision);
            Ok(())
        }.await;
        db.finish(result).await
    }

    fn fixture() -> (app_token::AppTokenInfo, store::ContextRows) {
        let organization = crate::util::uuid7::new_uuid();
        let binding = app_token::AppTokenInfo {
            user_id: crate::util::uuid7::new_uuid(),
            client_id: "resource-client".into(),
            tenant_id: crate::util::uuid7::new_uuid(),
            organization_id: organization,
            application_id: crate::util::uuid7::new_uuid(),
            audience: "stores".into(),
            jti: crate::util::uuid7::new_uuid(),
            scope: "store:read".into(),
            expires_at: Utc::now() + chrono::Duration::minutes(5),
            session_id: crate::util::uuid7::new_uuid(),
            membership_id: crate::util::uuid7::new_uuid(),
            member_type: "EMPLOYEE".into(),
            identity_version: 1,
            account_version: 1,
        };
        let rows = store::ContextRows {
            business_expires_at: Some(binding.expires_at),
            identity: (
                "employee".into(),
                "员工".into(),
                "tenant".into(),
                "租户".into(),
                "组织".into(),
                "/组织".into(),
                "门店".into(),
                false,
            ),
            menu_rows: Vec::new(),
            roles: Vec::new(),
            grants: vec![("store".into(), "read".into(), "ORG".into())],
            subtree: vec![organization],
            can_manage_platform: false,
            runtime: (
                "TRUSTED".into(),
                "HTML".into(),
                "https://example.invalid/app".into(),
                None,
                None,
            ),
            permissions: vec!["store:read".into()],
            authorization_version: "kernel-revision-one".into(),
        };
        (binding, rows)
    }

    #[test]
    fn kernel_revision_changes_both_context_versions_without_new_wire_fields() {
        let (binding, mut rows) = fixture();
        let original = render(
            binding.clone(),
            serde_json::from_value(serde_json::to_value(&rows).unwrap()).unwrap(),
        )
        .unwrap();
        let original_revision = revision(&rows, &binding).unwrap();
        rows.authorization_version = "kernel-revision-two".into();
        assert_ne!(revision(&rows, &binding).unwrap(), original_revision);
        let changed = render(binding, rows).unwrap();
        assert_ne!(original["contextVersion"], changed["contextVersion"]);
        assert!(changed.get("authorizationVersion").is_none());
        assert_eq!(changed["permissions"], json!(["store:read"]));
        assert_eq!(changed["dataGrants"][0]["scope"], "ORG");
    }

    #[test]
    fn context_expires_at_the_earliest_kernel_transition() {
        let (binding, mut rows) = fixture();
        let deadline = Utc::now() + chrono::Duration::seconds(2);
        rows.business_expires_at = Some(deadline);
        let context = render(binding, rows).unwrap();
        assert_eq!(
            DateTimeForTest::parse_from_rfc3339(context["expiresAt"].as_str().unwrap())
                .unwrap()
                .with_timezone(&Utc),
            deadline
        );
    }

    #[test]
    fn unsupported_projection_and_customer_never_enter_employee_context() {
        let (binding, mut rows) = fixture();
        rows.grants[0].2 = "TENANT".into();
        assert!(render(binding, rows).is_err());
        let (mut binding, rows) = fixture();
        binding.member_type = "CUSTOMER".into();
        assert!(render(binding, rows).is_err());
    }

    type DateTimeForTest = chrono::DateTime<chrono::FixedOffset>;
}
