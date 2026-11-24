mod admission_policy;
pub(crate) use users::require_scope_unchanged_in_tx;
#[cfg(test)]
mod admission_policy_tests;
mod app_authorize;
pub mod app_context;
pub mod app_members;
mod app_organizations;
pub mod application_releases;
mod application_setup;
pub(crate) use application_setup::actor_permissions as platform_application_permissions;
pub mod applications;
pub mod audit;
pub mod auth;
mod contact;
pub mod departments;
pub mod external;
pub mod maps;
pub mod menus;
pub mod monitor;
pub mod notifications;
mod onboarding;
pub mod organizations;
#[cfg(test)]
mod permission_source_tests;
mod platform_settings;
pub mod positions;
pub mod regions;
mod resource_directories;
mod retention;
pub mod roles;
pub mod search;
mod sessions;
pub mod tenants;
pub mod users;

use std::collections::HashMap;

use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{http::StatusCode, Json, Router};
use serde_json::{json, Value};

use crate::state::AppState;

#[cfg(test)]
pub fn api_router() -> Router<AppState> {
    api_router_for_deployment(false)
}

pub fn api_router_for_deployment(identity_remote: bool) -> Router<AppState> {
    let _ = identity_remote;
    let identity_routes = crate::oidc::remote_admin_routes();
    Router::new()
        .route("/api/health", get(health))
        .route(
            "/api/apps/session-token",
            axum::routing::post(crate::app_capabilities::issue),
        )
        .merge(app_authorize::routes())
        .merge(resource_directories::routes())
        .merge(crate::observability::routes())
        .merge(auth::routes())
        .merge(identity_routes)
        .merge(crate::bff::routes())
        .merge(crate::context_selection_http::routes())
        .merge(crate::customer_portal::routes())
        .merge(tenants::routes())
        .merge(applications::routes())
        .merge(crate::application_entries::routes())
        .merge(crate::micro_proxy::routes())
        .merge(application_releases::routes())
        .merge(application_setup::routes())
        .merge(crate::managed_deployments::routes())
        .merge(crate::artifact_distribution::routes())
        .merge(retention::routes())
        .merge(app_context::routes())
        .merge(app_members::routes())
        .merge(app_organizations::routes())
        .merge(crate::data_policies::routes())
        .merge(crate::interface_catalog::routes())
        .merge(menus::routes())
        .merge(maps::routes())
        .merge(organizations::routes())
        .merge(departments::routes())
        .merge(positions::routes())
        .merge(users::routes())
        .merge(crate::membership_lifecycle::routes())
        .merge(crate::membership_relation_management::routes())
        .merge(roles::routes())
        .merge(regions::routes())
        .merge(search::routes())
        .merge(sessions::routes())
        .merge(external::routes())
        .merge(notifications::routes())
        .merge(platform_settings::routes())
        .merge(monitor::routes())
        .merge(audit::routes())
}

#[cfg(test)]
#[tokio::test]
async fn retired_relationship_and_data_grant_routes_are_absent() {
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgresql://unused@127.0.0.1:1/unused")
        .unwrap();
    let config = crate::config::Config::from_values(&HashMap::new()).unwrap();
    let app = api_router().with_state(AppState::new(pool, std::sync::Arc::new(config)));
    for (method, path) in [
        ("GET", "/api/data-grants"),
        ("PATCH", "/api/data-grants"),
        ("GET", "/api/data-grants/options"),
        ("POST", "/api/data-grants/preview"),
        (
            "GET",
            "/api/roles/019a0000-0000-7000-8000-000000000001/users",
        ),
        (
            "PUT",
            "/api/roles/019a0000-0000-7000-8000-000000000001/users",
        ),
        (
            "GET",
            "/api/users/019a0000-0000-7000-8000-000000000001/roles",
        ),
        (
            "PUT",
            "/api/users/019a0000-0000-7000-8000-000000000001/roles",
        ),
        (
            "GET",
            "/api/users/019a0000-0000-7000-8000-000000000001/memberships",
        ),
        (
            "PUT",
            "/api/users/019a0000-0000-7000-8000-000000000001/memberships",
        ),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{method} {path}");
    }
}

/// 分页参数 (page ≥ 1, 1 ≤ size ≤ 200) → (page, size, offset)
pub(crate) fn paging(params: &HashMap<String, String>) -> (i64, i64, i64) {
    saas_platform_backend::paging::Paging::from_raw(
        params.get("page").map(String::as_str),
        params.get("size").map(String::as_str),
    )
    .parts()
}

/// 分页响应 {"records":[...],"total":n,"page":p,"size":s}
pub(crate) fn page_json(records: Vec<Value>, total: i64, page: i64, size: i64) -> Value {
    json!({"records": records, "total": total, "page": page, "size": size})
}

async fn health(axum::extract::State(state): axum::extract::State<AppState>) -> Response {
    let db_up = tokio::time::timeout(
        std::time::Duration::from_secs(1),
        sqlx::query_scalar::<_, i32>("SELECT 1").fetch_one(&state.pool),
    )
    .await
    .is_ok_and(|value| value.is_ok());
    let identity_up = if state.config.identity_remote_enabled {
        tokio::time::timeout(std::time::Duration::from_secs(1), async {
            let client = state.config.identity_http_client.as_ref()?;
            let origin = state.config.identity_service_url.as_deref()?;
            let issuer = state.config.oidc_issuer.as_deref()?;
            let mut response = client
                .get(format!("{origin}/health/ready"))
                .send()
                .await
                .ok()?;
            if response.status().as_u16() != 200 {
                return None;
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = response.chunk().await.ok()? {
                if bytes.len() + chunk.len() > 8192 {
                    return None;
                }
                bytes.extend_from_slice(&chunk);
            }
            let body: Value = serde_json::from_slice(&bytes).ok()?;
            (body == json!({"status":"UP","service":"saas-identity","issuer":issuer})).then_some(())
        })
        .await
        .is_ok_and(|result| result.is_some())
    } else {
        true
    };
    let mut body = json!({"status":if db_up && identity_up {"UP"} else {"DOWN"},
        "version":"1.0.0","database":if db_up {"UP"} else {"DOWN"}});
    if state.config.identity_remote_enabled {
        body["identity"] = json!(if identity_up { "UP" } else { "DOWN" });
    }
    if db_up && identity_up {
        (StatusCode::OK, Json(body)).into_response()
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, Json(body)).into_response()
    }
}
