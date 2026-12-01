//! Application-owned operation proof plus a fresh platform STORE projection.
//! Directory metadata never proves a business record's SELF ownership.
use crate::util::uuid7::ParseUuid7;
mod store;

use axum::http::HeaderMap;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use uuid::Uuid;

use crate::{directory_authorization::Access, error::AppError, state::AppState, util::hash};

const WINDOW_SECONDS: i64 = 3;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct LookupQuery {
    pub(crate) resource: String,
    pub(crate) action: String,
    pub(crate) page: Option<i64>,
    pub(crate) size: Option<i64>,
    pub(crate) q: Option<String>,
}

struct Search {
    page: i64,
    size: i64,
    keyword: String,
}

fn search(query: &LookupQuery, single: bool) -> Result<Search, AppError> {
    if single && (query.page.is_some() || query.size.is_some() || query.q.is_some()) {
        return Err(AppError::bad_request("单组织校验不接受分页或搜索参数"));
    }
    let result = Search {
        page: query.page.unwrap_or(1),
        size: query.size.unwrap_or(20),
        keyword: query.q.as_deref().unwrap_or("").trim().to_owned(),
    };
    if !(1..=1_000_000).contains(&result.page)
        || !(1..=50).contains(&result.size)
        || result.keyword.contains('\0')
        || result.keyword.chars().count() > 100
    {
        return Err(AppError::bad_request("组织目录分页或搜索参数超出范围"));
    }
    Ok(result)
}

fn uuid(value: &Value) -> Result<Uuid, AppError> {
    value
        .as_str()
        .and_then(|text| text.parse_uuid7().ok())
        .filter(|id: &Uuid| !id.is_nil())
        .ok_or_else(|| AppError::unauthorized("应用组织上下文无效"))
}

fn ids(value: &Value) -> Result<Vec<Uuid>, AppError> {
    let values = value
        .as_array()
        .filter(|items| items.len() <= 10000)
        .ok_or_else(|| AppError::unauthorized("应用组织范围无效"))?;
    let result = values.iter().map(uuid).collect::<Result<Vec<_>, _>>()?;
    if result.iter().collect::<BTreeSet<_>>().len() != result.len() {
        return Err(AppError::unauthorized("应用组织范围无效"));
    }
    Ok(result)
}

/// 组织目录只受应用令牌携带的组织上限约束。
fn allowed_organizations(context: &Value, current: Uuid) -> Result<Option<Vec<Uuid>>, AppError> {
    match context.get("organizationScopeIds") {
        Some(Value::Null) => Ok(None),
        Some(value) => {
            let values = ids(value)?;
            if !values.contains(&current) {
                return Err(AppError::unauthorized("应用组织范围无效"));
            }
            Ok(Some(values))
        }
        None => Ok(Some(vec![current])),
    }
}

pub(crate) async fn lookup(
    state: &AppState,
    code: &str,
    headers: &HeaderMap,
    query: LookupQuery,
    target: Option<Uuid>,
) -> Result<Value, AppError> {
    lookup_with_access(state, code, Access::Internal(headers), query, target).await
}

pub(crate) async fn lookup_with_access(
    state: &AppState,
    code: &str,
    access: Access<'_>,
    query: LookupQuery,
    target: Option<Uuid>,
) -> Result<Value, AppError> {
    let deadline = Utc::now() + chrono::Duration::seconds(WINDOW_SECONDS);
    tokio::time::timeout(
        std::time::Duration::from_secs(WINDOW_SECONDS as u64),
        lookup_inner(state, code, access, query, target, deadline),
    )
    .await
    .map_err(|_| AppError::Unavailable)?
}

async fn lookup_inner(
    state: &AppState,
    code: &str,
    access: Access<'_>,
    query: LookupQuery,
    target: Option<Uuid>,
    mut deadline: DateTime<Utc>,
) -> Result<Value, AppError> {
    if target.is_some_and(|id| !crate::util::uuid7::is_uuid_v7(id)) {
        return Err(AppError::bad_request("组织 ID 无效"));
    }
    let search = search(&query, target.is_some())?;
    let checked = access.context(state, code).await?;
    let context = &checked.context;
    let app = uuid(&context["application"]["id"])?;
    let user = uuid(&context["user"]["id"])?;
    let tenant = uuid(&context["tenant"]["id"])?;
    let current = uuid(&context["organization"]["id"])?;
    let permission = format!("{}:{}", query.resource, query.action);
    if !context["permissions"]
        .as_array()
        .is_some_and(|values| values.iter().any(|v| v.as_str() == Some(&permission)))
    {
        return Err(AppError::forbidden("缺少组织用途操作权限"));
    }
    let allowed = allowed_organizations(context, current)?;
    let first = store::load(
        &state.pool,
        tenant,
        app,
        allowed.as_deref(),
        &search,
        target,
    )
    .await?;
    if target.is_some() && first.records.is_empty() {
        return Err(AppError::not_found("组织不存在或不在授权范围内"));
    }
    // An independent statement detects target type/state/application-grant or
    // metadata changes not represented by the actor's context version.
    if access
        .revalidate(state, code, checked.revision)
        .await?
        .is_some()
    {
        return Err(AppError::Unavailable);
    }
    let latest = store::load(
        &state.pool,
        tenant,
        app,
        allowed.as_deref(),
        &search,
        target,
    )
    .await?;
    if serde_json::to_value(&first).map_err(anyhow::Error::from)?
        != serde_json::to_value(&latest).map_err(anyhow::Error::from)?
    {
        return Err(AppError::Unavailable);
    }
    let context_deadline = crate::directory_authorization::context_deadline(&checked)?;
    deadline = deadline
        .min(context_deadline)
        .min(checked.binding.expires_at);
    for row in &latest.records {
        if let Some(expiry) = row.authority_expires_at {
            deadline = deadline.min(expiry);
        }
    }
    if deadline <= Utc::now() {
        return Err(AppError::Unavailable);
    }
    let expires = deadline.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let mut records = Vec::with_capacity(latest.records.len());
    for row in latest.records {
        let revision = hash::sha256_hex(&serde_json::to_string(&row).map_err(anyhow::Error::from)?);
        let mut value = serde_json::to_value(row).map_err(anyhow::Error::from)?;
        if let Some(object) = value.as_object_mut() {
            object.remove("updatedAt");
            object.remove("authorityExpiresAt");
        }
        value["contractVersion"] = json!("1.0");
        value["contextVersion"] = context["contextVersion"].clone();
        value["revision"] = json!(revision);
        value["expiresAt"] = json!(expires);
        records.push(value);
    }
    let response = if target.is_some() {
        records
            .into_iter()
            .next()
            .ok_or_else(|| AppError::not_found("组织不存在"))?
    } else {
        json!({"contractVersion":"1.0","contextVersion":context["contextVersion"],"expiresAt":expires,
            "records":records,"total":latest.total,"page":search.page,"size":search.size})
    };
    if serde_json::to_vec(&response)
        .map_err(anyhow::Error::from)?
        .len()
        > 1024 * 1024
    {
        return Err(AppError::bad_request("组织目录响应超过 1 MiB 上限"));
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn organization_ceiling_never_escapes_the_application_scope() {
        let current = crate::util::uuid7::new_uuid();
        let child = crate::util::uuid7::new_uuid();
        let other = crate::util::uuid7::new_uuid();
        let context = json!({"organizationScopeIds":[current,child]});
        assert_eq!(
            allowed_organizations(&context, current).unwrap(),
            Some(vec![current, child])
        );
        assert_eq!(
            allowed_organizations(&json!({"organizationScopeIds":Value::Null}), current).unwrap(),
            None
        );
        assert_eq!(
            allowed_organizations(&json!({}), current).unwrap(),
            Some(vec![current])
        );
        assert!(allowed_organizations(&json!({"organizationScopeIds":[other]}), current).is_err());
    }
}
