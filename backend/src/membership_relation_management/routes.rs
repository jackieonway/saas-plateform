use super::Kind;
use crate::{
    error::AppError,
    extractors::{ApiJson, CurrentUser},
    state::AppState,
    util::uuid7,
};
use axum::{
    extract::{rejection::QueryRejection, DefaultBodyLimit, Path, Query, State},
    http::HeaderMap,
    routing::{get, post},
    Json, Router,
};
use saas_platform_backend::membership_relations::{plan::StrictValue, Target};
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .merge(super::customizations::routes())
        .route(
            "/api/memberships/{id}/departments",
            get(read_departments).put(write_departments),
        )
        .route(
            "/api/memberships/{id}/position-assignments",
            get(read_positions).put(write_positions),
        )
        .route(
            "/api/memberships/{id}/roles",
            get(read_roles).put(write_roles),
        )
        .route("/api/permission-previews", post(preview))
        .route("/api/permission-options", get(options))
        .route("/api/permission-operations/{id}", get(result))
        .layer(DefaultBodyLimit::max(1024 * 1024))
}
macro_rules! handlers {
    ($read:ident,$write:ident,$kind:expr) => {
        async fn $read(
            State(state): State<AppState>,
            actor: CurrentUser,
            Path(id): Path<String>,
        ) -> Result<Json<Value>, AppError> {
            Ok(Json(
                super::read(&state, &actor, uuid7::parse_uuid(&id)?, $kind).await?,
            ))
        }
        async fn $write(
            State(state): State<AppState>,
            actor: CurrentUser,
            headers: HeaderMap,
            Path(id): Path<String>,
            ApiJson(body): ApiJson<StrictValue>,
        ) -> Result<Json<Value>, AppError> {
            Ok(Json(
                super::change(
                    &state,
                    &actor,
                    uuid7::parse_uuid(&id)?,
                    $kind,
                    body.0,
                    false,
                    &headers,
                )
                .await?,
            ))
        }
    };
}
handlers!(read_departments, write_departments, Kind::Departments);
handlers!(read_positions, write_positions, Kind::Positions);
handlers!(read_roles, write_roles, Kind::Roles);
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Preview {
    kind: Kind,
    target: Target,
    request: Value,
}
async fn preview(
    State(state): State<AppState>,
    actor: CurrentUser,
    headers: HeaderMap,
    ApiJson(body): ApiJson<StrictValue>,
) -> Result<Json<Value>, AppError> {
    if let Some(kind) = body.0["kind"]
        .as_str()
        .and_then(|s| s.strip_prefix("policy-"))
    {
        let object = body
            .0
            .as_object()
            .ok_or_else(|| AppError::bad_request("预览须为对象"))?;
        if object.len() != 3 {
            return Err(AppError::bad_request("策略预览包含未知字段"));
        }
        let target = body.0["target"]
            .as_str()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| AppError::bad_request("策略预览target须为UUIDv7"))?;
        uuid7::validate_uuid(target)?;
        return crate::data_policies::routes::preview(
            &state,
            &actor,
            kind,
            target,
            body.0["request"].clone(),
            &headers,
        )
        .await
        .map(Json);
    }
    let body: Preview = serde_json::from_value(body.0)
        .map_err(|_| AppError::bad_request("预览必须包含kind、完整target及request"))?;
    uuid7::validate_uuid(body.target.membership_id)?;
    uuid7::validate_uuid(body.target.organization_id)?;
    uuid7::validate_uuid(body.target.tenant_id)?;
    // Resolve and authorize the exact supplied context, not just a path member.
    super::options(&state, &actor, body.target, body.kind).await?;
    Ok(Json(
        super::change(
            &state,
            &actor,
            body.target.membership_id,
            body.kind,
            body.request,
            true,
            &headers,
        )
        .await?,
    ))
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Options {
    kind: String,
    tenant_id: Uuid,
    organization_id: Uuid,
    membership_id: Option<Uuid>,
}
async fn options(
    State(state): State<AppState>,
    actor: CurrentUser,
    query: Result<Query<Options>, QueryRejection>,
) -> Result<Json<Value>, AppError> {
    let Query(q) =
        query.map_err(|_| AppError::bad_request("候选目录参数缺失、未知或格式不合法"))?;
    if matches!(q.kind.as_str(), "policies" | "resources") {
        return crate::data_policies::routes::options(
            &state,
            &actor,
            q.organization_id,
            &q.kind,
            0,
        )
        .await
        .map(Json);
    }
    let membership_id = q
        .membership_id
        .ok_or_else(|| AppError::bad_request("成员目录缺少membershipId"))?;
    let kind = match q.kind.as_str() {
        "departments" => Kind::Departments,
        "positions" => Kind::Positions,
        "roles" => Kind::Roles,
        _ => return Err(AppError::bad_request("本阶段不支持该候选目录用途")),
    };
    for id in [q.tenant_id, q.organization_id, membership_id] {
        uuid7::validate_uuid(id)?;
    }
    Ok(Json(
        super::options(
            &state,
            &actor,
            Target {
                tenant_id: q.tenant_id,
                organization_id: q.organization_id,
                membership_id,
            },
            kind,
        )
        .await?,
    ))
}
async fn result(
    State(state): State<AppState>,
    actor: CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, AppError> {
    let parsed = uuid7::parse_uuid(&id)?;
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM data_policy_operations WHERE id=$1)")
            .bind(parsed)
            .fetch_one(&state.pool)
            .await?;
    if exists {
        return crate::data_policies::routes::result(&state, &actor, parsed)
            .await
            .map(Json);
    }
    Ok(Json(
        super::result(&state, &actor, uuid7::parse_uuid(&id)?).await?,
    ))
}
