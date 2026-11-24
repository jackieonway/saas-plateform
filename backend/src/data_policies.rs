//! Candidate policy management with consumer publish gates.
pub(crate) mod model;
pub(crate) mod platform_registry;
pub(crate) mod query_catalog;
pub(crate) mod query_registry;
pub(crate) mod routes;
pub(crate) mod store;
use crate::{
    authorization,
    error::AppError,
    extractors::CurrentUser,
    state::AppState,
    util::{audit, hash},
};
use axum::http::HeaderMap;
use model::Rule;
pub(crate) use routes::routes;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

pub(crate) fn native_resources() -> Vec<Value> {
    let mut resources = query_catalog::native_resources();
    resources.push(json!({"resource":"notification","action":"publish",
        "conditions":["ORGANIZATION_RELATION","ORGANIZATION_SET"],
        "binding":"notification-publication-target"}));
    resources
}

pub(crate) fn supports_native_resource(resource: &str, action: &str) -> bool {
    query_catalog::supports(resource, action) || (resource == "notification" && action == "publish")
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Request {
    expected_version: String,
    operation_id: Uuid,
    reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    preview_token: Option<String>,
    #[serde(flatten)]
    body: Body,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(untagged)]
enum Body {
    Create(Create),
    Draft(Draft),
    Publish(Publish),
    Status(Status),
    Links(Links),
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Create {
    organization_id: Uuid,
    application_id: Uuid,
    name: String,
    code: String,
    rules: Vec<Rule>,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Draft {
    name: String,
    code: String,
    rules: Vec<Rule>,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Publish {
    draft_version: i64,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Status {
    status: String,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Links {
    policy_ids: Vec<Uuid>,
}

fn parse(raw: Value, kind: &str) -> Result<Request, AppError> {
    // Flattened untagged enums do not provide strict outer-field checks themselves.
    let keys = match kind {
        "create" => vec!["organizationId", "applicationId", "name", "code", "rules"],
        "draft" => vec!["name", "code", "rules"],
        "publish" => vec!["draftVersion"],
        "status" => vec!["status"],
        "links" => vec!["policyIds"],
        _ => return Err(AppError::bad_request("未知策略操作")),
    };
    let object = raw
        .as_object()
        .ok_or_else(|| AppError::bad_request("策略请求须为对象"))?;
    if object.keys().any(|k| {
        !keys.contains(&k.as_str())
            && !["expectedVersion", "operationId", "reason", "previewToken"].contains(&k.as_str())
    }) || keys.iter().any(|k| !object.contains_key(*k))
    {
        return Err(AppError::bad_request("策略完整请求缺少字段或包含未知字段"));
    }
    let mut meta = object.clone();
    let mut body = serde_json::Map::new();
    for key in keys {
        body.insert(key.into(), meta.remove(key).unwrap_or(Value::Null));
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Meta {
        expected_version: String,
        operation_id: Uuid,
        reason: String,
        #[serde(default)]
        preview_token: Option<String>,
    }
    let m: Meta = serde_json::from_value(Value::Object(meta))
        .map_err(|_| AppError::bad_request("策略元字段不合法"))?;
    let value = Value::Object(body);
    let body = match kind {
        "create" => Body::Create(serde_json::from_value(value).map_err(bad)?),
        "draft" => Body::Draft(serde_json::from_value(value).map_err(bad)?),
        "publish" => Body::Publish(serde_json::from_value(value).map_err(bad)?),
        "status" => Body::Status(serde_json::from_value(value).map_err(bad)?),
        _ => Body::Links(serde_json::from_value(value).map_err(bad)?),
    };
    if !crate::util::uuid7::is_uuid_v7(m.operation_id)
        || m.expected_version.len() != 64
        || !m
            .expected_version
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        || m.reason.trim().is_empty()
        || m.reason.trim().chars().count() > 500
        || m.reason.chars().any(char::is_control)
    {
        return Err(AppError::bad_request("操作ID、版本或原因不合法"));
    }
    Ok(Request {
        expected_version: m.expected_version,
        operation_id: m.operation_id,
        reason: m.reason.trim().into(),
        preview_token: m.preview_token,
        body,
    })
}
fn bad(_: serde_json::Error) -> AppError {
    AppError::bad_request("策略字段、条件或枚举不合法")
}

fn public_snapshot(snapshot: &Value) -> Value {
    json!({"policies":snapshot["policies"],"links":snapshot["links"]})
}

pub(crate) async fn authorize(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
    org: Uuid,
    permission: &str,
    write: bool,
) -> Result<Value, AppError> {
    if !state.config.membership_relations_enabled {
        return Err(AppError::forbidden("策略候选接口尚未开放"));
    }
    // Hold actor and directory rows through commit; final proof still rechecks expiry.
    sqlx::query("SELECT id FROM users WHERE id=$1 FOR SHARE")
        .bind(actor.user_id)
        .execute(&mut **tx)
        .await?;
    sqlx::query("SELECT id FROM platform_sessions WHERE id=$1 FOR SHARE")
        .bind(actor.session_id)
        .execute(&mut **tx)
        .await?;
    sqlx::query(
        "SELECT id FROM memberships WHERE user_id=$1 AND organization_id=$2 ORDER BY id FOR SHARE",
    )
    .bind(actor.user_id)
    .bind(actor.org_id)
    .execute(&mut **tx)
    .await?;
    let proof = authorization::require_employee_context_in_tx(tx, actor).await?;
    let menus = authorization::context_menu_rows_in_tx(tx, actor, None).await?;
    if !authorization::permissions_of(&menus).contains(permission) {
        return Err(AppError::forbidden("缺少当前策略管理权限"));
    }
    let platform =
        crate::membership_lifecycle::access::is_actual_platform_root_in_tx(tx, actor).await?;
    if write && !platform {
        return Err(AppError::forbidden("策略写入仅允许实际平台租户根组织"));
    }
    let ancestors:Vec<Uuid>=sqlx::query_scalar("WITH RECURSIVE chain AS (SELECT id,parent_id FROM organizations WHERE id=$1 UNION SELECT o.id,o.parent_id FROM organizations o JOIN chain c ON o.id=c.parent_id) SELECT id FROM chain").bind(org).fetch_all(&mut **tx).await?;
    let tenant:Uuid=sqlx::query_scalar("SELECT o.tenant_id FROM organizations o JOIN tenants t ON t.id=o.tenant_id WHERE o.id=$1 AND org_chain_active(o.id) AND (org_chain_expires_at(o.id) IS NULL OR org_chain_expires_at(o.id)>clock_timestamp()) AND t.status='ENABLED' AND (t.expires_at IS NULL OR t.expires_at>clock_timestamp())").bind(org).fetch_optional(&mut **tx).await?.ok_or_else(||AppError::not_found("有效组织不存在"))?;
    let platform_super_admin = platform && proof.is_super_admin;
    if !platform && (tenant != actor.tenant_id || !ancestors.contains(&actor.org_id)) {
        return Err(AppError::forbidden("目标不在当前组织读取范围"));
    }
    if !platform_super_admin
        && !state
            .config
            .data_grant_policy
            .management_scopes
            .iter()
            .any(|s| {
                s.tenant_id == tenant
                    && (s.organization_id == org
                        || (s.include_descendants && ancestors.contains(&s.organization_id)))
                    && if write { s.write } else { s.read }
            })
    {
        return Err(AppError::forbidden("目标超出显式策略管理范围"));
    }
    Ok(
        json!({"proof":proof,"menus":menus,"scope":state.config.data_grant_policy,"tenant":tenant,"organization":org,"platform":platform}),
    )
}

/// 新目录登记只是配置候选；正式生效还必须具有已核验的执行接入。
async fn ensure_integration_ready(
    tx: &mut Transaction<'_, Postgres>,
    app: Uuid,
    rules: &[Rule],
) -> Result<(), AppError> {
    for rule in rules {
        let status: Option<String> = sqlx::query_scalar(
            "SELECT c.integration_status FROM api_operation_data_capabilities c              JOIN api_operations o ON o.id=c.operation_id              WHERE o.application_id=$1 AND c.resource=$2 AND c.action=$3                AND o.status='ENABLED' AND o.supports_data_permission=true              ORDER BY c.version DESC LIMIT 1",
        )
        .bind(app)
        .bind(&rule.resource)
        .bind(&rule.action)
        .fetch_optional(&mut **tx)
        .await?;
        match status.as_deref() {
            Some("READY") => {}
            Some("INVALID") => {
                return Err(AppError::conflict("接口执行接入已失效，请先完成核验"));
            }
            _ => {
                return Err(AppError::conflict("接口执行接入尚未就绪，不能发布生效"));
            }
        }
    }
    Ok(())
}

pub(crate) async fn checked_rules(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    org: Uuid,
    app: Uuid,
    rules: &[Rule],
    publishing: bool,
) -> Result<(), AppError> {
    let native: bool = sqlx::query_scalar(
        "SELECT code='system' FROM applications WHERE id=$1 AND status='ENABLED'",
    )
    .bind(app)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| AppError::bad_request("有效应用不存在"))?;
    model::validate(rules, native)?;
    if publishing {
        ensure_integration_ready(tx, app, rules).await?;
    }
    for rule in rules {
        if !native {
            state
                .config
                .data_grant_policy
                .operation(app, &rule.resource, &rule.action)
                .ok_or_else(|| AppError::bad_request("资源操作未登记"))?;
            if publishing {
                resource_rule_scope(state, app, rule)?;
            }
        }
        for condition in rule.allow.any_of.iter().flat_map(|g| &g.all_of) {
            let (items, departments) = match condition {
                model::Condition::OrganizationSet { items } => (items, false),
                model::Condition::DepartmentSet { items, .. } => (items, true),
                _ => continue,
            };
            for item in items {
                let allowed: bool = if departments {
                    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM departments WHERE id=$1 AND organization_id=$2 AND department_chain_enabled(id))").bind(item.id).bind(org).fetch_one(&mut **tx).await?
                } else {
                    sqlx::query_scalar("SELECT EXISTS(WITH RECURSIVE subtree AS(SELECT id,tenant_id FROM organizations WHERE id=$2 UNION SELECT o.id,o.tenant_id FROM organizations o JOIN subtree s ON o.parent_id=s.id AND o.tenant_id=s.tenant_id) SELECT 1 FROM subtree WHERE id=$1 AND org_chain_active(id))").bind(item.id).bind(org).fetch_one(&mut **tx).await?
                };
                if !allowed {
                    return Err(AppError::bad_request("指定对象不在策略组织受控目录内"));
                }
            }
        }
    }
    Ok(())
}

/// Shared structural proof for a Source.rule and all policy activation paths.
/// The caller must still reject non-null retain/exclude, omit disabled or
/// functionless pairs, and expand the selected organization's COMPLETE current
/// subtree under its independently authenticated tenant/organization ceiling.
/// Never derive a scope from resolved organization IDs.
pub(crate) fn organization_rule_scope(rule: &Rule) -> Result<Option<&'static str>, AppError> {
    model::validate(std::slice::from_ref(rule), false)?;
    let mut scope = None;
    for group in &rule.allow.any_of {
        // Reuse the typed pure-relation proof; intersections, sets, department
        // and subject relations fail even if today's resolved IDs happen to fit.
        let one = Rule {
            resource: rule.resource.clone(),
            action: rule.action.clone(),
            allow: model::Allow {
                any_of: vec![group.clone()],
            },
        };
        let next = match model::organization_scope(&one)? {
            "ORG" => "ORG",
            "ORG_SUBTREE" | "TENANT" => "ORG_SUBTREE",
            _ => return Err(AppError::conflict("消费者无法等价表达策略条件")),
        };
        scope = Some(merge_organization_scopes(scope, next)?);
    }
    Ok(scope)
}

/// These two exact relations share the same organization and hard ceiling.
/// Their union is the complete subtree; SELF and arbitrary scopes have no proof.
pub(crate) fn merge_organization_scopes(
    current: Option<&str>,
    next: &str,
) -> Result<&'static str, AppError> {
    match (current, next) {
        (None | Some("ORG"), "ORG") => Ok("ORG"),
        (None | Some("ORG") | Some("ORG_SUBTREE"), "ORG_SUBTREE")
        | (Some("ORG_SUBTREE"), "ORG") => Ok("ORG_SUBTREE"),
        _ => Err(AppError::conflict("消费者无法证明策略组合等价")),
    }
}

fn resource_rule_scope(
    state: &AppState,
    app: Uuid,
    rule: &Rule,
) -> Result<Option<&'static str>, AppError> {
    let scope = organization_rule_scope(rule)?;
    if let Some(scope) = scope {
        if state
            .config
            .data_grant_policy
            .organization_policy_scope(app, &rule.resource, &rule.action, scope)
            .is_none()
        {
            return Err(AppError::conflict("消费者未登记等价组织范围能力"));
        }
    }
    Ok(scope)
}

async fn change(
    state: &AppState,
    actor: &CurrentUser,
    id: Uuid,
    kind: &str,
    raw: Value,
    preview: bool,
    headers: &HeaderMap,
) -> Result<Value, AppError> {
    let mut request = parse(raw, kind)?;
    let mut tx = store::begin(&state.pool).await?;
    let org = match &request.body {
        Body::Create(c) => c.organization_id,
        _ => store::organization(&mut tx, id, kind == "links").await?,
    };
    let permission = match kind {
        "publish" | "status" => "system:data-policy:publish",
        "links" => "system:position:data-policy",
        _ => "system:data-policy:write",
    };
    authorize(state, &mut tx, actor, org, permission, true).await?;
    let auth = authorize(state, &mut tx, actor, org, "system:data-policy:read", false).await?;
    if preview && kind == "publish" {
        authorize(state, &mut tx, actor, org, "system:data-policy:read", false).await?;
    }
    let proof = authorization::require_employee_context_in_tx(&mut tx, actor).await?;
    let token = request.preview_token.take();
    let digest = hash::sha256_hex(&serde_json::to_string(&request).map_err(bad)?);
    if !preview {
        if let Some((member,session,old_kind,target,old_digest,result))=sqlx::query_as::<_,(Uuid,Uuid,String,Uuid,String,Value)>("SELECT actor_membership_id,session_id,kind,target_id,digest,result FROM data_policy_operations WHERE id=$1").bind(request.operation_id).fetch_optional(&mut *tx).await? {
            if member!=proof.membership_id||session!=actor.session_id||old_kind!=kind||target!=id||old_digest!=digest {return Err(AppError::conflict("operationId 已绑定其他意图或身份"));} tx.commit().await?; return Ok(result);
        }
    }
    let before = store::snapshot(&mut tx, org).await?;
    let version = store::version(&before, &auth);
    if version != request.expected_version {
        return Err(AppError::conflict(
            "策略、目录、身份或管理边界已变化，请重读",
        ));
    }
    store::validate_body(state, &mut tx, id, org, &request.body).await?;
    if preview {
        let token = Uuid::now_v7().to_string() + &Uuid::now_v7().to_string();
        sqlx::query("INSERT INTO data_policy_previews VALUES($1,$2,$3,$4,$5,$6,$7,$8,clock_timestamp()+interval '3 minutes')").bind(hash::sha256_hex(&token)).bind(request.operation_id).bind(proof.membership_id).bind(actor.session_id).bind(kind).bind(id).bind(&digest).bind(&version).execute(&mut *tx).await?;
        request.preview_token = Some(token.clone());
        let impact = store::impact(&mut tx, id, kind == "links").await?;
        let result = json!({"targetId":id,"kind":kind,"version":version,"before":public_snapshot(&before),"after":request.body,"request":request,"previewToken":token,"expiresAt":chrono::Utc::now()+chrono::Duration::minutes(3),"impact":impact,"runtimeActivated":false});
        authorize(state, &mut tx, actor, org, permission, true).await?;
        if authorize(state, &mut tx, actor, org, "system:data-policy:read", false).await? != auth {
            return Err(AppError::conflict("预览期间权限发生变化"));
        }
        tx.commit().await?;
        return Ok(result);
    }
    let valid:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM data_policy_previews WHERE token_hash=$1 AND operation_id=$2 AND actor_membership_id=$3 AND session_id=$4 AND kind=$5 AND target_id=$6 AND digest=$7 AND version=$8 AND expires_at>clock_timestamp())").bind(hash::sha256_hex(&token.ok_or_else(||AppError::bad_request("缺少预览凭证"))?)).bind(request.operation_id).bind(proof.membership_id).bind(actor.session_id).bind(kind).bind(id).bind(&digest).bind(&version).fetch_one(&mut *tx).await?;
    if !valid {
        return Err(AppError::conflict("预览不存在、过期或与当前意图不匹配"));
    }
    let result_id = store::apply(&mut tx, id, org, &request.body).await?;
    authorize(state, &mut tx, actor, org, permission, true).await?;
    if authorize(state, &mut tx, actor, org, "system:data-policy:read", false).await? != auth {
        return Err(AppError::conflict("提交期间身份或边界已变化"));
    }
    let after = store::snapshot(&mut tx, org).await?;
    let detail=json!({"operationId":request.operation_id,"kind":kind,"targetId":result_id,"reason":request.reason,"before":public_snapshot(&before),"after":public_snapshot(&after)}).to_string();
    audit::write_in_tx(
        &mut tx,
        audit::AuditInfo {
            user_id: Some(actor.user_id),
            username: &actor.username,
            tenant_id: auth["tenant"].as_str().and_then(|s| s.parse().ok()),
            organization_id: Some(org),
            action: "DATA_POLICY_CHANGE",
            detail: &detail,
            ip: &audit::client_ip(headers),
            user_agent: &audit::ua_of(headers),
        },
    )
    .await?;
    let audit_id:i64=sqlx::query_scalar("SELECT id FROM audit_logs WHERE user_id=$1 AND action='DATA_POLICY_CHANGE' AND detail=$2 ORDER BY id DESC LIMIT 1").bind(actor.user_id).bind(&detail).fetch_one(&mut *tx).await?;
    let versions = after["policies"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["id"] == json!(result_id)));
    let result = json!({"policyId":result_id,"operationId":request.operation_id,"auditId":audit_id,"draftVersion":versions.map(|r|&r["draft_version"]),"publishedVersion":versions.map(|r|&r["published_version"]),"version":store::version(&after,&auth),"snapshot":public_snapshot(&after),"runtimeActivated":false});
    sqlx::query("INSERT INTO data_policy_operations(id,actor_membership_id,session_id,kind,target_id,digest,result) VALUES($1,$2,$3,$4,$5,$6,$7)").bind(request.operation_id).bind(proof.membership_id).bind(actor.session_id).bind(kind).bind(id).bind(digest).bind(&result).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(result)
}

#[cfg(test)]
mod resource_scope_tests {
    use super::*;

    fn relation(name: &str) -> Value {
        json!({"type":"ORGANIZATION_RELATION","relation":name})
    }
    fn rule(groups: Vec<Vec<Value>>) -> Rule {
        serde_json::from_value(json!({"resource":"ticket","action":"read","allow":{
            "anyOf":groups.into_iter().map(|all| json!({"allOf":all})).collect::<Vec<_>>()
        }}))
        .unwrap()
    }

    #[test]
    fn scope_proof_normalizes_only_complete_organization_relations() {
        assert_eq!(organization_rule_scope(&rule(vec![])).unwrap(), None);
        for (name, expected) in [
            ("CURRENT_ORG", "ORG"),
            ("CURRENT_ORG_SUBTREE", "ORG_SUBTREE"),
            ("TENANT_WITHIN_CEILING", "ORG_SUBTREE"),
        ] {
            assert_eq!(
                organization_rule_scope(&rule(vec![vec![relation(name)]])).unwrap(),
                Some(expected)
            );
        }
        let mixed = rule(vec![
            vec![relation("CURRENT_ORG")],
            vec![relation("CURRENT_ORG_SUBTREE")],
        ]);
        assert_eq!(
            organization_rule_scope(&mixed).unwrap(),
            Some("ORG_SUBTREE")
        );
        assert!(organization_rule_scope(&rule(vec![vec![
            relation("CURRENT_ORG"),
            relation("CURRENT_ORG_SUBTREE")
        ]]))
        .is_err());
        for atom in [
            json!({"type":"SUBJECT_RELATION","relation":"MEMBER_SELF"}),
            json!({"type":"ORGANIZATION_SET","items":[]}),
            json!({"type":"DEPARTMENT_SET","target":"MEMBER_DEPARTMENTS","items":[]}),
        ] {
            assert!(organization_rule_scope(&rule(vec![vec![atom]])).is_err());
        }
        assert!(merge_organization_scopes(Some("ORG"), "SELF").is_err());
        assert!(merge_organization_scopes(Some("SELF"), "ORG").is_err());
        assert!(serde_json::from_value::<Rule>(json!({"resource":"ticket","action":"read","allow":{"anyOf":[{"allOf":[relation("UNKNOWN")]}]}})).is_err());
    }
}
