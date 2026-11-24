use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::error::AppError;
use crate::extractors::{ApiJson, CurrentUser};
use crate::state::AppState;
use crate::util::uuid7;

use super::service::{self, CreateMembership, ExpectedVersion, IdentityTransition, StatusChange};

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/memberships", get(list).post(create))
        .route("/api/memberships/capabilities", get(capabilities))
        .route("/api/memberships/{id}", get(detail).delete(delete))
        .route("/api/memberships/{id}/status", put(status))
        .route(
            "/api/memberships/{id}/second-identity",
            post(second_identity),
        )
        .route(
            "/api/memberships/{id}/replace-identity",
            post(replace_identity),
        )
}

/// Report the same server gates enforced by lifecycle mutations. Reading them
/// stays available to authorized employee administrators while writes are closed.
async fn capabilities(
    State(state): State<AppState>,
    actor: CurrentUser,
) -> Result<Json<Value>, AppError> {
    let proof = crate::authorization::require_employee_context(&state.pool, &actor).await?;
    let permissions = state.context_permissions(&actor).await?;
    if ![
        "system:user",
        "system:user:write",
        "system:customer",
        "system:customer:write",
        "system:role:assign",
        "system:account:write",
        "system:account:reset-password",
    ]
    .iter()
    .any(|permission| permissions.contains(*permission))
    {
        return Err(AppError::forbidden("无成员或账号管理权限"));
    }
    let platform = state.is_platform_context(&actor).await?;
    if crate::authorization::require_employee_context(&state.pool, &actor).await? != proof {
        return Err(AppError::unauthorized("成员身份已在能力读取期间变更"));
    }
    Ok(Json(json!({
        "lifecycleEnabled": state.config.membership_lifecycle_enabled,
        "customerMembershipsEnabled": state.config.customer_memberships_enabled,
        "dualMembershipsEnabled": state.config.dual_memberships_enabled,
        "employee": {
            "canRead": permissions.contains("system:user"),
            "canWrite": state.config.membership_lifecycle_enabled && permissions.contains("system:user:write"),
        },
        "customer": {
            "canRead": permissions.contains("system:customer"),
            "canWrite": state.config.membership_lifecycle_enabled && state.config.customer_memberships_enabled && permissions.contains("system:customer:write"),
        },
        "employeeRelations": {
            "enabled": state.config.membership_relations_enabled,
            "canReadDepartments": permissions.contains("system:user") && permissions.contains("system:user:write"),
            "canReadPositions": permissions.contains("system:user") && permissions.contains("system:position:assign"),
        },
        "canAssignRoles": permissions.contains("system:role:assign"),
        "canManageAccount": platform && permissions.contains("system:account:write"),
        "canResetPassword": platform && permissions.contains("system:account:reset-password"),
    })))
}

async fn list(
    State(state): State<AppState>,
    actor: CurrentUser,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<Value>, AppError> {
    service::list(&state, &actor, &params).await.map(Json)
}

async fn detail(
    State(state): State<AppState>,
    actor: CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, AppError> {
    service::detail(&state, &actor, uuid7::parse_uuid(&id)?)
        .await
        .map(Json)
}

async fn create(
    State(state): State<AppState>,
    actor: CurrentUser,
    headers: HeaderMap,
    ApiJson(input): ApiJson<CreateMembership>,
) -> Result<Json<Value>, AppError> {
    service::create(&state, &actor, &headers, input)
        .await
        .map(Json)
}

async fn status(
    State(state): State<AppState>,
    actor: CurrentUser,
    Path(id): Path<String>,
    headers: HeaderMap,
    ApiJson(input): ApiJson<StatusChange>,
) -> Result<Json<Value>, AppError> {
    service::change_status(&state, &actor, &headers, uuid7::parse_uuid(&id)?, input)
        .await
        .map(Json)
}

async fn delete(
    State(state): State<AppState>,
    actor: CurrentUser,
    Path(id): Path<String>,
    headers: HeaderMap,
    ApiJson(input): ApiJson<ExpectedVersion>,
) -> Result<Json<Value>, AppError> {
    service::delete(&state, &actor, &headers, uuid7::parse_uuid(&id)?, input)
        .await
        .map(Json)
}

async fn second_identity(
    State(state): State<AppState>,
    actor: CurrentUser,
    Path(id): Path<String>,
    headers: HeaderMap,
    ApiJson(input): ApiJson<IdentityTransition>,
) -> Result<Json<Value>, AppError> {
    service::transition(
        &state,
        &actor,
        &headers,
        uuid7::parse_uuid(&id)?,
        input,
        false,
    )
    .await
    .map(Json)
}

async fn replace_identity(
    State(state): State<AppState>,
    actor: CurrentUser,
    Path(id): Path<String>,
    headers: HeaderMap,
    ApiJson(input): ApiJson<IdentityTransition>,
) -> Result<Json<Value>, AppError> {
    service::transition(
        &state,
        &actor,
        &headers,
        uuid7::parse_uuid(&id)?,
        input,
        true,
    )
    .await
    .map(Json)
}
