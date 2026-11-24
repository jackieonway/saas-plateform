use super::*;
use crate::extractors::ApiJson;
use axum::{extract::State, http::HeaderMap, Json};
use serde::Deserialize;

#[derive(Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct QueryRegistration {
    pub application_id: Uuid,
    pub menu_id: Uuid,
    pub name: String,
    pub resource: String,
    pub action: String,
    pub status: String,
}

fn validate(input: &QueryRegistration) -> Result<(), AppError> {
    let name_len = input.name.trim().chars().count();
    let identifier = |s: &str| {
        !s.is_empty()
            && s.len() <= 100
            && s.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
    };
    if name_len == 0
        || name_len > 100
        || input.name.chars().any(char::is_control)
        || !identifier(&input.resource)
        || !identifier(&input.action)
        || !matches!(input.status.as_str(), "ENABLED" | "DISABLED")
    {
        return Err(AppError::bad_request("接口名称、权限键或状态不合法"));
    }
    Ok(())
}

async fn org_for_application(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
    application: Uuid,
) -> Result<Uuid, AppError> {
    let Some(org) = crate::membership_lifecycle::access::is_actual_platform_root_in_tx(tx, actor)
        .await?
        .then_some(actor.org_id)
    else {
        return Err(AppError::forbidden("仅实际平台根可维护查询接口目录"));
    };
    authorize(state, tx, actor, org, "system:data-policy:write", true).await?;
    sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM applications WHERE id=$1 AND status='ENABLED')",
    )
    .bind(application)
    .fetch_one(&mut **tx)
    .await?
    .then_some(org)
    .ok_or_else(|| AppError::bad_request("应用不存在或已停用"))
}

pub(crate) async fn save(
    State(state): State<AppState>,
    actor: CurrentUser,
    headers: HeaderMap,
    ApiJson(input): ApiJson<QueryRegistration>,
) -> Result<Json<Value>, AppError> {
    validate(&input)?;
    let mut tx = store::begin(&state.pool).await?;
    sqlx::query("SELECT lock_member_relation_writes()")
        .execute(&mut *tx)
        .await?;
    let org = org_for_application(&state, &mut tx, &actor, input.application_id).await?;
    let menu: Option<(String, String)> = sqlx::query_as(
        "SELECT path,type FROM menus WHERE id=$1 AND application_id=$2 AND status='ENABLED'",
    )
    .bind(input.menu_id)
    .bind(input.application_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((_menu_path, menu_type)) = menu else {
        return Err(AppError::bad_request("菜单不属于该应用或已停用"));
    };
    if menu_type != "MENU" {
        return Err(AppError::bad_request("查询接口只能归属具体菜单"));
    }
    let (code,): (String,) = sqlx::query_as("SELECT code FROM applications WHERE id=$1")
        .bind(input.application_id)
        .fetch_one(&mut *tx)
        .await?;
    let application = state
        .config
        .data_grant_policy
        .applications
        .iter()
        .find(|application| application.application_id == input.application_id);
    let declared_candidate = query_catalog::candidates(input.application_id, &code, application)
        .into_iter()
        .find(|candidate| candidate.resource == input.resource && candidate.action == input.action);
    let before:Option<Value>=sqlx::query_scalar("SELECT jsonb_build_object('name',name,'method',method,'path',path,'resource',resource,'action',action,'menuId',menu_id,'status',status) FROM data_query_endpoints WHERE application_id=$1 AND resource=$2 AND action=$3").bind(input.application_id).bind(&input.resource).bind(&input.action).fetch_optional(&mut *tx).await?;
    let registered_candidate = before.as_ref().map(|value| query_catalog::QueryCandidate {
        application_id: input.application_id,
        application_code: code.clone(),
        resource: input.resource.clone(),
        action: input.action.clone(),
        method: value["method"].as_str().unwrap_or_default().to_owned(),
        path: value["path"].as_str().unwrap_or_default().to_owned(),
        menu_path: value["menuId"].as_str().unwrap_or_default().to_owned(),
        name: value["name"].as_str().unwrap_or_default().to_owned(),
        conditions: vec!["ORGANIZATION_RELATION".to_owned()],
        binding: "external-projection".to_owned(),
        member_type: None,
        implemented: true,
        configurable: true,
    });
    let candidate = declared_candidate.or(registered_candidate);
    let after = if let Some(candidate) = candidate {
        if !candidate.implemented || !candidate.configurable {
            return Err(AppError::conflict("接口尚未接入运行时数据过滤"));
        }
        if input.status == "ENABLED" && before.is_some() {
            let drift = before.as_ref().is_some_and(|value| {
                value["method"].as_str() != Some(candidate.method.as_str())
                    || value["path"].as_str() != Some(candidate.path.as_str())
            });
            if drift {
                return Err(AppError::conflict("登记接口与后台声明漂移，不能启用"));
            }
        }
        if code == "system" && candidate.menu_path != _menu_path {
            return Err(AppError::bad_request("内置接口必须归属后台声明的菜单"));
        }
        sqlx::query("INSERT INTO data_query_endpoints(application_id,menu_id,name,method,path,resource,action,status) VALUES($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT(application_id,resource,action) DO UPDATE SET menu_id=EXCLUDED.menu_id,name=EXCLUDED.name,method=EXCLUDED.method,path=EXCLUDED.path,status=EXCLUDED.status,updated_at=clock_timestamp()")
            .bind(input.application_id).bind(input.menu_id).bind(input.name.trim()).bind(&candidate.method).bind(&candidate.path).bind(&input.resource).bind(&input.action).bind(&input.status).execute(&mut *tx).await?;
        json!({"applicationId":input.application_id,"menuId":input.menu_id,"name":input.name.trim(),"method":candidate.method,"path":candidate.path,"resource":input.resource,"action":input.action,"status":input.status})
    } else {
        if input.status != "DISABLED" || before.is_none() {
            return Err(AppError::bad_request("接口未在后台注册或应用未声明"));
        }
        sqlx::query("UPDATE data_query_endpoints SET name=$4,status='DISABLED',updated_at=clock_timestamp() WHERE application_id=$1 AND resource=$2 AND action=$3")
            .bind(input.application_id).bind(&input.resource).bind(&input.action).bind(input.name.trim()).execute(&mut *tx).await?;
        json!({"applicationId":input.application_id,"menuId":input.menu_id,"name":input.name.trim(),"method":before.as_ref().and_then(|value| value["method"].as_str()),"path":before.as_ref().and_then(|value| value["path"].as_str()),"resource":input.resource,"action":input.action,"status":"DISABLED"})
    };
    let detail=json!({"applicationId":input.application_id,"resource":input.resource,"action":input.action,"before":before,"after":after}).to_string();
    audit::write_in_tx(
        &mut tx,
        audit::AuditInfo {
            user_id: Some(actor.user_id),
            username: &actor.username,
            tenant_id: Some(actor.tenant_id),
            organization_id: Some(org),
            action: "DATA_QUERY_ENDPOINT_CHANGE",
            detail: &detail,
            ip: &audit::client_ip(&headers),
            user_agent: &audit::ua_of(&headers),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"saved":true})))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn valid() -> QueryRegistration {
        serde_json::from_value(json!({"applicationId":Uuid::now_v7(),"menuId":Uuid::now_v7(),"name":"员工列表查询","resource":"employee-member","action":"read","status":"ENABLED"})).unwrap()
    }
    #[test]
    fn registration_contract_rejects_client_technical_fields() {
        let mut raw = serde_json::to_value(valid()).unwrap();
        raw["method"] = json!("POST");
        raw["path"] = json!("/api/other");
        assert!(serde_json::from_value::<QueryRegistration>(raw).is_err());
    }

    #[test]
    fn registration_validation_rejects_unsafe_or_empty_fields() {
        assert!(validate(&valid()).is_ok());
        for (key, value) in [
            ("name", json!("")),
            ("resource", json!("Employee")),
            ("status", json!("UNKNOWN")),
        ] {
            let mut raw = serde_json::to_value(valid()).unwrap();
            raw[key] = value;
            assert!(
                validate(&serde_json::from_value(raw).unwrap()).is_err(),
                "{}",
                key
            );
        }
    }
}
