//! 全平台查询接口目录：统一读取内置声明、外部声明和平台登记，并保护策略引用。
use super::*;
use crate::extractors::ApiJson;
use axum::{extract::State, http::HeaderMap, Json};
use serde::Deserialize;

#[derive(Clone, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PlatformRegistration {
    pub application_id: Uuid,
    pub menu_id: Uuid,
    pub name: String,
    pub method: String,
    pub path: String,
    pub resource: Option<String>,
    pub action: Option<String>,
    pub status: String,
}

#[derive(Clone, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PlatformDelete {
    pub application_id: Uuid,
    pub resource: String,
    pub action: String,
}

fn valid_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 100
        && value.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

fn validate(input: &PlatformRegistration) -> Result<(), AppError> {
    let name_len = input.name.trim().chars().count();
    if name_len == 0
        || name_len > 100
        || input.name.chars().any(char::is_control)
        || !matches!(input.method.as_str(), "GET" | "POST")
        || !input.path.starts_with('/')
        || input.path.starts_with("//")
        || input.path.len() > 300
        || input.path.contains(['?', '#', '\\'])
        || input.path.chars().any(char::is_control)
        || input.resource.is_some() != input.action.is_some()
        || input
            .resource
            .as_deref()
            .is_some_and(|value| !valid_identifier(value))
        || input
            .action
            .as_deref()
            .is_some_and(|value| !valid_identifier(value))
        || !matches!(input.status.as_str(), "ENABLED" | "DISABLED")
    {
        return Err(AppError::bad_request(
            "接口名称、方法、路径、权限键或状态不合法",
        ));
    }
    Ok(())
}

#[derive(Clone, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PlatformUpdate {
    pub application_id: Uuid,
    pub menu_id: Uuid,
    pub name: String,
    pub resource: String,
    pub action: String,
    pub status: String,
}

fn validate_update(input: &PlatformUpdate) -> Result<(), AppError> {
    let name_len = input.name.trim().chars().count();
    if name_len == 0
        || name_len > 100
        || input.name.chars().any(char::is_control)
        || !valid_identifier(&input.resource)
        || !valid_identifier(&input.action)
        || !matches!(input.status.as_str(), "ENABLED" | "DISABLED")
    {
        return Err(AppError::bad_request("接口名称、权限键或状态不合法"));
    }
    Ok(())
}

fn platform_identity(application_code: &str, method: &str, path: &str) -> (String, String) {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!("{method}\n{path}").as_bytes());
    let suffix = hex::encode(&digest[..8]);
    let application = application_code
        .to_ascii_lowercase()
        .replace(['_', '.'], "-");
    let application = if application.is_empty() {
        "application".to_owned()
    } else {
        application
    };
    (
        format!("catalog-{application}"),
        format!("http-{}-{}", method.to_ascii_lowercase(), suffix),
    )
}

async fn platform_root(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
) -> Result<Uuid, AppError> {
    let Some(org) = crate::membership_lifecycle::access::is_actual_platform_root_in_tx(tx, actor)
        .await?
        .then_some(actor.org_id)
    else {
        return Err(AppError::forbidden("仅实际平台根可维护全平台查询接口目录"));
    };
    authorize(state, tx, actor, org, "system:data-policy:write", true).await?;
    Ok(org)
}

fn external_application(
    state: &AppState,
    application_id: Uuid,
) -> Option<&crate::data_grants::policy::ApplicationPolicy> {
    state
        .config
        .data_grant_policy
        .applications
        .iter()
        .find(|application| application.application_id == application_id)
}

async fn menu_belongs(
    tx: &mut Transaction<'_, Postgres>,
    application_id: Uuid,
    menu_id: Uuid,
) -> Result<(), AppError> {
    let menu: Option<(String, String)> = sqlx::query_as(
        "SELECT path,type FROM menus WHERE id=$1 AND application_id=$2 AND status='ENABLED'",
    )
    .bind(menu_id)
    .bind(application_id)
    .fetch_optional(&mut **tx)
    .await?;
    match menu {
        Some((_, kind)) if kind == "MENU" => Ok(()),
        Some(_) => Err(AppError::bad_request("查询接口只能归属具体菜单")),
        None => Err(AppError::bad_request("菜单不属于该应用或已停用")),
    }
}

async fn has_policy_reference(
    tx: &mut Transaction<'_, Postgres>,
    application_id: Uuid,
    resource: &str,
    action: &str,
) -> Result<bool, AppError> {
    let exists = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(
           SELECT 1 FROM data_policies p
           WHERE p.application_id=$1 AND (
             EXISTS (
               SELECT 1 FROM jsonb_array_elements(p.draft) rule
               WHERE rule->>'resource'=$2 AND rule->>'action'=$3
             )
             OR EXISTS (SELECT 1 FROM data_policy_rules r WHERE r.policy_id=p.id AND r.resource=$2 AND r.action=$3)
           )
         )",
    )
    .bind(application_id)
    .bind(resource)
    .bind(action)
    .fetch_one(&mut **tx)
    .await?;
    Ok(exists)
}

pub(crate) async fn catalog(
    State(state): State<AppState>,
    actor: CurrentUser,
) -> Result<Json<Value>, AppError> {
    let mut tx = store::begin(&state.pool).await?;
    let org = platform_root(&state, &mut tx, &actor).await?;
    let applications: Vec<(Uuid, String, String)> = sqlx::query_as(
        "SELECT id,code,name FROM applications WHERE status='ENABLED' ORDER BY sort_order,name,id",
    )
    .fetch_all(&mut *tx)
    .await?;
    let mut output = Vec::new();
    for (id, code, name) in applications {
        let menus: Vec<Value> = sqlx::query_scalar(
            "SELECT jsonb_build_object('id',id,'parentId',parent_id,'name',title,'path',path,'type',type) FROM menus WHERE application_id=$1 AND status='ENABLED' AND type IN ('DIR','MENU') ORDER BY sort_order,id LIMIT 1001",
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
        let registered: Vec<Value> = sqlx::query_scalar(
            "SELECT jsonb_build_object('applicationId',application_id,'menuId',menu_id,'name',name,'method',method,'path',path,'resource',resource,'action',action,'status',status) FROM data_query_endpoints WHERE application_id=$1 ORDER BY resource,action",
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
        let application = external_application(&state, id);
        let declared = query_catalog::candidates(id, &code, application);
        let capabilities: Vec<Value> = application
            .into_iter()
            .flat_map(|application| &application.capabilities)
            .map(|capability| json!({"resource":capability.resource,"action":capability.action,"scopes":capability.scopes}))
            .collect();
        let mut endpoints = Vec::new();
        for candidate in declared {
            let registration = registered.iter().find(|row| {
                row["resource"] == json!(candidate.resource)
                    && row["action"] == json!(candidate.action)
            });
            let menu_id = registration
                .and_then(|row| row["menuId"].as_str())
                .and_then(|menu_id| {
                    menus
                        .iter()
                        .find(|menu| menu["id"] == json!(menu_id))
                        .map(|menu| menu["id"].clone())
                })
                .or_else(|| {
                    menus
                        .iter()
                        .find(|menu| menu["path"] == json!(candidate.menu_path))
                        .map(|menu| menu["id"].clone())
                });
            endpoints.push(json!({
                "applicationId": id, "applicationCode": code, "applicationName": name,
                "menuId": menu_id, "name": registration.and_then(|row| row["name"].as_str()).unwrap_or(candidate.name.as_str()),
                "method": candidate.method, "path": candidate.path, "resource": candidate.resource,
                "action": candidate.action, "status": registration.and_then(|row| row["status"].as_str()).unwrap_or("ENABLED"),
                "builtin": code == "system", "declared": true, "registered": registration.is_some(),
                "capability": candidate.binding != "orphaned",
            }));
        }
        for row in registered {
            let declared = endpoints.iter().any(|endpoint| {
                endpoint["resource"] == row["resource"] && endpoint["action"] == row["action"]
            });
            if declared {
                continue;
            }
            let mut endpoint = row;
            endpoint["applicationCode"] = json!(code);
            endpoint["applicationName"] = json!(name);
            endpoint["builtin"] = json!(false);
            endpoint["declared"] = json!(false);
            endpoint["registered"] = json!(true);
            let resource = endpoint["resource"].as_str().unwrap_or_default();
            let action = endpoint["action"].as_str().unwrap_or_default();
            endpoint["capability"] = json!(application.is_some_and(|application| application
                .capabilities
                .iter()
                .any(|capability| capability.resource == resource && capability.action == action)));
            endpoints.push(endpoint);
        }
        output.push(json!({"id":id,"code":code,"name":name,"menus":menus,"capabilities":capabilities,"endpoints":endpoints}));
    }
    tx.commit().await?;
    Ok(Json(json!({"organizationId":org,"applications":output})))
}

pub(crate) async fn create(
    State(state): State<AppState>,
    actor: CurrentUser,
    headers: HeaderMap,
    ApiJson(input): ApiJson<PlatformRegistration>,
) -> Result<Json<Value>, AppError> {
    validate(&input)?;
    let mut tx = store::begin(&state.pool).await?;
    sqlx::query("SELECT lock_member_relation_writes()")
        .execute(&mut *tx)
        .await?;
    let org = platform_root(&state, &mut tx, &actor).await?;
    let (code,): (String,) =
        sqlx::query_as("SELECT code FROM applications WHERE id=$1 AND status='ENABLED'")
            .bind(input.application_id)
            .fetch_one(&mut *tx)
            .await?;
    let application = external_application(&state, input.application_id);
    let declared = match (input.resource.as_deref(), input.action.as_deref()) {
        (Some(resource), Some(action)) => {
            let declared = application.is_some_and(|application| {
                application.capabilities.iter().any(|capability| {
                    capability.resource == resource && capability.action == action
                })
            });
            if !declared {
                return Err(AppError::bad_request("权限键未在该应用capabilities中登记"));
            }
            true
        }
        (None, None) => false,
        _ => return Err(AppError::bad_request("权限键必须同时提供resource和action")),
    };
    let (resource, action) = if declared {
        (
            input.resource.unwrap_or_default(),
            input.action.unwrap_or_default(),
        )
    } else {
        platform_identity(&code, &input.method, &input.path)
    };
    menu_belongs(&mut tx, input.application_id, input.menu_id).await?;
    let existing = sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM data_query_endpoints WHERE application_id=$1 AND resource=$2 AND action=$3)")
        .bind(input.application_id).bind(&resource).bind(&action).fetch_one(&mut *tx).await?;
    if existing {
        return Err(AppError::conflict("查询接口已登记"));
    }
    sqlx::query("INSERT INTO data_query_endpoints(application_id,menu_id,name,method,path,resource,action,status) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
        .bind(input.application_id).bind(input.menu_id).bind(input.name.trim()).bind(&input.method).bind(&input.path).bind(&resource).bind(&action).bind(&input.status).execute(&mut *tx).await?;
    audit::write_in_tx(&mut tx, audit::AuditInfo { user_id: Some(actor.user_id), username: &actor.username, tenant_id: Some(actor.tenant_id), organization_id: Some(org), action: "DATA_QUERY_ENDPOINT_CHANGE", detail: &json!({"operation":"CREATE","applicationId":input.application_id,"resource":resource,"action":action}).to_string(), ip: &audit::client_ip(&headers), user_agent: &audit::ua_of(&headers) }).await?;
    tx.commit().await?;
    Ok(Json(json!({"saved":true})))
}

pub(crate) async fn update(
    State(state): State<AppState>,
    actor: CurrentUser,
    headers: HeaderMap,
    ApiJson(input): ApiJson<PlatformUpdate>,
) -> Result<Json<Value>, AppError> {
    validate_update(&input)?;
    let mut tx = store::begin(&state.pool).await?;
    sqlx::query("SELECT lock_member_relation_writes()")
        .execute(&mut *tx)
        .await?;
    let org = platform_root(&state, &mut tx, &actor).await?;
    let (code,): (String,) =
        sqlx::query_as("SELECT code FROM applications WHERE id=$1 AND status='ENABLED'")
            .bind(input.application_id)
            .fetch_one(&mut *tx)
            .await?;
    menu_belongs(&mut tx, input.application_id, input.menu_id).await?;
    if code == "system" {
        let declared = query_catalog::candidates(input.application_id, &code, None)
            .into_iter()
            .find(|candidate| {
                candidate.resource == input.resource && candidate.action == input.action
            });
        let registered = sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM data_query_endpoints WHERE application_id=$1 AND resource=$2 AND action=$3)")
            .bind(input.application_id).bind(&input.resource).bind(&input.action).fetch_one(&mut *tx).await?;
        if !registered && declared.is_none() {
            return Err(AppError::bad_request("内置接口不存在"));
        }
        if let Some(declared) = declared {
            let menu_path: String = sqlx::query_scalar("SELECT path FROM menus WHERE id=$1")
                .bind(input.menu_id)
                .fetch_one(&mut *tx)
                .await?;
            if declared.menu_path != menu_path {
                return Err(AppError::bad_request("内置接口必须归属后台声明的菜单"));
            }
        }
    } else {
        let application = external_application(&state, input.application_id);
        let declared = application.is_some_and(|application| {
            application.capabilities.iter().any(|capability| {
                capability.resource == input.resource && capability.action == input.action
            })
        });
        let registered = sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM data_query_endpoints WHERE application_id=$1 AND resource=$2 AND action=$3)")
            .bind(input.application_id).bind(&input.resource).bind(&input.action).fetch_one(&mut *tx).await?;
        if !declared && !registered {
            return Err(AppError::bad_request("接口未在后台注册或应用未声明"));
        }
    }
    let before: Option<Value> = sqlx::query_scalar("SELECT jsonb_build_object('name',name,'menuId',menu_id,'method',method,'path',path,'status',status) FROM data_query_endpoints WHERE application_id=$1 AND resource=$2 AND action=$3")
        .bind(input.application_id).bind(&input.resource).bind(&input.action).fetch_optional(&mut *tx).await?;
    let application = external_application(&state, input.application_id);
    let candidate = query_catalog::candidates(input.application_id, &code, application)
        .into_iter()
        .find(|candidate| candidate.resource == input.resource && candidate.action == input.action);
    if let Some(candidate) = candidate.as_ref() {
        if !candidate.implemented || !candidate.configurable {
            return Err(AppError::conflict("接口尚未接入运行时数据过滤"));
        }
        if input.status == "ENABLED"
            && before.as_ref().is_some_and(|value| {
                value["method"].as_str() != Some(candidate.method.as_str())
                    || value["path"].as_str() != Some(candidate.path.as_str())
            })
        {
            return Err(AppError::conflict("登记接口与后台声明漂移，不能启用"));
        }
    } else if code == "system" || input.status == "ENABLED" {
        return Err(AppError::bad_request("接口未在后台注册或应用未声明"));
    }
    if before.is_none() {
        let candidate =
            candidate.ok_or_else(|| AppError::bad_request("接口未在后台注册或应用未声明"))?;
        sqlx::query("INSERT INTO data_query_endpoints(application_id,menu_id,name,method,path,resource,action,status) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
            .bind(input.application_id).bind(input.menu_id).bind(input.name.trim()).bind(&candidate.method).bind(&candidate.path).bind(&input.resource).bind(&input.action).bind(&input.status).execute(&mut *tx).await?;
    } else {
        sqlx::query("UPDATE data_query_endpoints SET menu_id=$4,name=$5,status=$6,updated_at=clock_timestamp() WHERE application_id=$1 AND resource=$2 AND action=$3")
            .bind(input.application_id).bind(&input.resource).bind(&input.action).bind(input.menu_id).bind(input.name.trim()).bind(&input.status).execute(&mut *tx).await?;
    }
    let after = json!({"applicationId":input.application_id,"menuId":input.menu_id,"name":input.name.trim(),"resource":input.resource,"action":input.action,"status":input.status});
    audit::write_in_tx(
        &mut tx,
        audit::AuditInfo {
            user_id: Some(actor.user_id),
            username: &actor.username,
            tenant_id: Some(actor.tenant_id),
            organization_id: Some(org),
            action: "DATA_QUERY_ENDPOINT_CHANGE",
            detail: &json!({"operation":"UPDATE","before":before,"after":after}).to_string(),
            ip: &audit::client_ip(&headers),
            user_agent: &audit::ua_of(&headers),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"saved":true})))
}

pub(crate) async fn delete(
    State(state): State<AppState>,
    actor: CurrentUser,
    headers: HeaderMap,
    ApiJson(input): ApiJson<PlatformDelete>,
) -> Result<Json<Value>, AppError> {
    let mut tx = store::begin(&state.pool).await?;
    sqlx::query("SELECT lock_member_relation_writes()")
        .execute(&mut *tx)
        .await?;
    let org = platform_root(&state, &mut tx, &actor).await?;
    let (code,): (String,) = sqlx::query_as("SELECT code FROM applications WHERE id=$1")
        .bind(input.application_id)
        .fetch_one(&mut *tx)
        .await?;
    if code == "system" {
        return Err(AppError::bad_request("内置接口不能删除"));
    }
    if has_policy_reference(
        &mut tx,
        input.application_id,
        &input.resource,
        &input.action,
    )
    .await?
    {
        return Err(AppError::conflict("接口已被数据策略引用，请先解除引用"));
    }
    let deleted = sqlx::query(
        "DELETE FROM data_query_endpoints WHERE application_id=$1 AND resource=$2 AND action=$3",
    )
    .bind(input.application_id)
    .bind(&input.resource)
    .bind(&input.action)
    .execute(&mut *tx)
    .await?;
    if deleted.rows_affected() == 0 {
        return Err(AppError::not_found("查询接口登记不存在"));
    }
    audit::write_in_tx(&mut tx, audit::AuditInfo { user_id: Some(actor.user_id), username: &actor.username, tenant_id: Some(actor.tenant_id), organization_id: Some(org), action: "DATA_QUERY_ENDPOINT_CHANGE", detail: &json!({"operation":"DELETE","applicationId":input.application_id,"resource":input.resource,"action":input.action}).to_string(), ip: &audit::client_ip(&headers), user_agent: &audit::ua_of(&headers) }).await?;
    tx.commit().await?;
    Ok(Json(json!({"deleted":true})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_registration_validation_rejects_unsafe_contract_fields() {
        let base = json!({"applicationId":Uuid::now_v7(),"menuId":Uuid::now_v7(),"name":"订单列表","method":"GET","path":"/api/orders","resource":"order","action":"read","status":"ENABLED"});
        let valid: PlatformRegistration = serde_json::from_value(base.clone()).unwrap();
        assert!(validate(&valid).is_ok());
        for (key, value) in [
            ("path", json!("//outside.example")),
            ("method", json!("DELETE")),
            ("resource", json!("Order")),
            ("status", json!("UNKNOWN")),
        ] {
            let mut raw = base.clone();
            raw[key] = value;
            let input: PlatformRegistration = serde_json::from_value(raw).unwrap();
            assert!(validate(&input).is_err(), "{}", key);
        }
    }
}
