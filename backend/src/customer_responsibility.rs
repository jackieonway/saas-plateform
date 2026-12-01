//! 客户成员的当前负责人维护入口。负责范围只信任这里的受控关联，不推断通用 owner。
use crate::{
    authorization,
    error::AppError,
    extractors::{ApiJson, CurrentUser},
    state::AppState,
    util::{audit, uuid7},
};
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    routing::get,
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

pub(crate) fn routes() -> Router<AppState> {
    Router::new().route(
        "/api/customer-members/{id}/responsibility",
        get(read).put(write),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Change {
    /// null 表示撤销当前负责人；关联历史仍保留。
    responsible_membership_id: Option<Uuid>,
    expected_version: i64,
    reason: String,
}

async fn actor_and_permission(
    state: &AppState,
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    actor: &CurrentUser,
    required: &str,
) -> Result<Uuid, AppError> {
    let proof = authorization::require_employee_context_in_tx(tx, actor).await?;
    let rows = authorization::context_menu_rows_in_tx(tx, actor, None).await?;
    let permissions = authorization::permissions_of(&rows);
    if !permissions.contains(required) {
        return Err(AppError::forbidden("缺少客户负责人维护权限"));
    }
    let scope = state.scoped_org_ids(actor).await?;
    crate::routes::require_scope_unchanged_in_tx(tx, actor, scope.as_deref()).await?;
    Ok(proof.membership_id)
}

async fn read(
    State(state): State<AppState>,
    actor: CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, AppError> {
    let id = uuid7::parse_uuid(&id)?;
    let mut tx = state.pool.begin().await?;
    actor_and_permission(&state, &mut tx, &actor, "system:customer").await?;
    let target = locate(&mut tx, &actor, id).await?;
    let row: Option<(Uuid, i64)> = sqlx::query_as(
        "SELECT responsible_membership_id,version FROM customer_member_responsibilities WHERE customer_membership_id=$1",
    )
    .bind(target)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(json!({
        "customerMembershipId":target,
        "responsibleMembershipId":row.map(|(id,_)|id),
        "version":row.map(|(_,v)|v),
    })))
}

async fn write(
    State(state): State<AppState>,
    actor: CurrentUser,
    headers: HeaderMap,
    Path(id): Path<String>,
    ApiJson(change): ApiJson<Change>,
) -> Result<Json<Value>, AppError> {
    let id = uuid7::parse_uuid(&id)?;
    if change.reason.trim().is_empty() || change.reason.len() > 500 {
        return Err(AppError::bad_request("变更原因必须为 1 至 500 字符"));
    }
    if let Some(responsible) = change.responsible_membership_id {
        if responsible.get_version_num() != 7 {
            return Err(AppError::bad_request("负责员工成员 ID 格式无效"));
        }
    }
    let mut tx = state.pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(918273646)")
        .execute(&mut *tx)
        .await?;
    let actor_membership =
        actor_and_permission(&state, &mut tx, &actor, "system:customer:write").await?;
    let target = locate(&mut tx, &actor, id).await?;
    let current: Option<(Uuid, i64)> = sqlx::query_as(
        "SELECT responsible_membership_id,version FROM customer_member_responsibilities WHERE customer_membership_id=$1 FOR UPDATE",
    )
    .bind(target)
    .fetch_optional(&mut *tx)
    .await?;
    let version = current.as_ref().map(|(_, v)| *v).unwrap_or(0);
    if version != change.expected_version {
        return Err(AppError::conflict("负责人关系版本已变化，请重新读取"));
    }
    if let Some((responsible, _)) = current {
        let next = version + 1;
        sqlx::query(
            "INSERT INTO customer_member_responsibility_history(id,customer_membership_id,responsible_membership_id,version,actor_membership_id,reason) VALUES($1,$2,$3,$4,$5,$6)",
        )
        .bind(Uuid::now_v7())
        .bind(target)
        .bind(responsible)
        .bind(next)
        .bind(actor_membership)
        .bind(change.reason.trim())
        .execute(&mut *tx)
        .await?;
    }
    let result = match change.responsible_membership_id {
        Some(responsible) => {
            let next = version + 1;
            sqlx::query(
                "INSERT INTO customer_member_responsibilities(customer_membership_id,responsible_membership_id,tenant_id,organization_id,version) \
                 VALUES($1,$2,$3,$4,$5) ON CONFLICT(customer_membership_id) DO UPDATE SET \
                 responsible_membership_id=EXCLUDED.responsible_membership_id,version=EXCLUDED.version,updated_at=clock_timestamp()",
            )
            .bind(target)
            .bind(responsible)
            .bind(actor.tenant_id)
            .bind(target_org(&mut tx, target).await?)
            .bind(next)
            .execute(&mut *tx)
            .await?;
            json!({"customerMembershipId":target,"responsibleMembershipId":responsible,"version":next})
        }
        None => {
            sqlx::query(
                "DELETE FROM customer_member_responsibilities WHERE customer_membership_id=$1",
            )
            .bind(target)
            .execute(&mut *tx)
            .await?;
            json!({"customerMembershipId":target,"responsibleMembershipId":null,"version":version + 1})
        }
    };
    tx.commit().await?;
    audit::write(
        &state.pool,
        audit::AuditInfo {
            user_id: Some(actor.user_id),
            username: &actor.username,
            tenant_id: Some(actor.tenant_id),
            organization_id: Some(actor.org_id),
            action: "CUSTOMER_RESPONSIBILITY_CHANGE",
            detail: &format!("{}:{}", id, change.reason.trim()),
            ip: &audit::client_ip(&headers),
            user_agent: &audit::ua_of(&headers),
        },
    )
    .await;
    Ok(Json(result))
}

async fn target_org(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    target: Uuid,
) -> Result<Uuid, AppError> {
    sqlx::query_scalar("SELECT organization_id FROM memberships WHERE id=$1")
        .bind(target)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| AppError::not_found("客户成员不存在"))
}

async fn locate(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    actor: &CurrentUser,
    target: Uuid,
) -> Result<Uuid, AppError> {
    let found: Option<Uuid> = sqlx::query_scalar(
        "SELECT m.id FROM memberships m JOIN organizations o ON o.id=m.organization_id \
         WHERE m.id=$1 AND m.member_type='CUSTOMER' AND m.status='ENABLED' AND o.tenant_id=$2",
    )
    .bind(target)
    .bind(actor.tenant_id)
    .fetch_optional(&mut **tx)
    .await?;
    found.ok_or_else(|| AppError::not_found("客户成员不存在或不在当前租户"))
}
