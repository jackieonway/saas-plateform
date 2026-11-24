//! 组织级岗位目录。员工关系沿用岗位名称，重命名在同一事务内更新引用。
use std::collections::HashMap;

use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    routing::{get, put},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::{
    error::AppError,
    extractors::{ApiJson, CurrentUser},
    state::AppState,
    util::{audit, uuid7},
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/positions/organizations", get(organizations))
        .route("/api/positions", get(list).post(create))
        .route("/api/positions/{id}", put(update).delete(delete))
}

#[derive(sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
struct Position {
    id: Uuid,
    organization_id: Uuid,
    name: String,
    code: String,
    description: String,
    sort_order: i32,
    status: String,
    member_count: i64,
}

const COLUMNS: &str = "p.id,p.organization_id,p.name,p.code,p.description,p.sort_order,p.status, \
    (SELECT count(DISTINCT a.membership_id) FROM membership_position_assignments a \
     JOIN memberships m ON m.id=a.membership_id AND m.organization_id=a.organization_id \
     WHERE a.position_id=p.id AND a.status='ENABLED' AND a.valid_from<=statement_timestamp() \
       AND (a.valid_until IS NULL OR a.valid_until>statement_timestamp()) \
       AND m.member_type='EMPLOYEE' AND m.status='ENABLED') AS member_count";

async fn organizations(
    State(state): State<AppState>,
    actor: CurrentUser,
) -> Result<Json<Value>, AppError> {
    state.require(&actor, "system:position").await?;
    super::departments::scoped_organization_options(&state, &actor)
        .await
        .map(Json)
}

async fn list(
    State(state): State<AppState>,
    actor: CurrentUser,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<Value>, AppError> {
    let assignment = match params.get("purpose").map(String::as_str) {
        None => false,
        Some("member-assignment") => true,
        _ => return Err(AppError::bad_request("不支持的岗位目录用途")),
    };
    state
        .require(
            &actor,
            if assignment {
                "system:user:write"
            } else {
                "system:position"
            },
        )
        .await?;
    let org = uuid7::parse_uuid(
        params
            .get("organizationId")
            .ok_or_else(|| AppError::bad_request("缺少 organizationId"))?,
    )?;
    state.ensure_org_scope(&actor, org, "组织").await?;
    let rows: Vec<Position> = sqlx::query_as(&format!("SELECT {COLUMNS} FROM positions p WHERE p.organization_id=$1 AND (NOT $2 OR p.status='ENABLED') ORDER BY p.sort_order,p.created_at,p.id"))
        .bind(org).bind(assignment).fetch_all(&state.pool).await?;
    if assignment {
        Ok(Json(json!(rows.iter().map(|p| json!({"id":p.id,"organizationId":p.organization_id,"name":p.name,"code":p.code,"status":p.status})).collect::<Vec<_>>())))
    } else {
        Ok(Json(json!(rows)))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PositionBody {
    organization_id: String,
    name: String,
    code: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    sort_order: i32,
    #[serde(default = "enabled")]
    status: String,
}
fn enabled() -> String {
    "ENABLED".into()
}

fn validate(body: &PositionBody) -> Result<(), AppError> {
    if !(1..=50).contains(&body.name.trim().chars().count()) {
        return Err(AppError::bad_request("岗位名称须为 1～50 字"));
    }
    if body.code.is_empty()
        || body.code.len() > 32
        || !body
            .code
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    {
        return Err(AppError::bad_request(
            "岗位编码须为 1～32 位字母、数字、下划线或中划线",
        ));
    }
    if body.description.chars().count() > 255 || !(0..=9999).contains(&body.sort_order) {
        return Err(AppError::bad_request("岗位说明或排序超出范围"));
    }
    if !matches!(body.status.as_str(), "ENABLED" | "DISABLED") {
        return Err(AppError::bad_request("岗位状态无效"));
    }
    Ok(())
}

async fn write_authority(
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
    org: Uuid,
) -> Result<Uuid, AppError> {
    crate::membership_lifecycle::access::require_in_tx(tx, actor, "system:position").await?;
    let allowed: Option<Uuid> = sqlx::query_scalar("WITH RECURSIVE scope AS (SELECT id,tenant_id FROM organizations WHERE id=$1 AND tenant_id=$2 UNION SELECT o.id,o.tenant_id FROM organizations o JOIN scope s ON o.parent_id=s.id WHERE o.tenant_id=$2) SELECT o.tenant_id FROM organizations o WHERE o.id=$3 AND (EXISTS(SELECT 1 FROM scope WHERE id=o.id) OR EXISTS(SELECT 1 FROM organizations root JOIN tenants t ON t.id=root.tenant_id WHERE root.id=$1 AND t.id=$2 AND t.is_platform AND root.parent_id IS NULL)) FOR KEY SHARE OF o")
        .bind(actor.org_id).bind(actor.tenant_id).bind(org).fetch_optional(&mut **tx).await?;
    allowed.ok_or_else(|| AppError::not_found("组织不存在"))
}

fn database_error(error: sqlx::Error) -> AppError {
    if error
        .as_database_error()
        .is_some_and(|e| e.is_unique_violation())
    {
        AppError::conflict("同一组织的岗位名称或编码已存在")
    } else {
        error.into()
    }
}

async fn audit_change(
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
    headers: &HeaderMap,
    tenant: Uuid,
    org: Uuid,
    action: &'static str,
    detail: &str,
) -> Result<(), AppError> {
    audit::write_in_tx(
        tx,
        audit::AuditInfo {
            user_id: Some(actor.user_id),
            username: &actor.username,
            tenant_id: Some(tenant),
            organization_id: Some(org),
            action,
            detail,
            ip: &audit::client_ip(headers),
            user_agent: &audit::ua_of(headers),
        },
    )
    .await
}

async fn create(
    State(state): State<AppState>,
    actor: CurrentUser,
    headers: HeaderMap,
    ApiJson(body): ApiJson<PositionBody>,
) -> Result<Json<Value>, AppError> {
    validate(&body)?;
    let org = uuid7::parse_uuid(&body.organization_id)?;
    let mut tx = state.pool.begin().await?;
    if state.config.membership_relations_enabled {
        sqlx::query("SELECT lock_member_relation_writes()")
            .execute(&mut *tx)
            .await?;
    }
    let tenant = write_authority(&mut tx, &actor, org).await?;
    let id = uuid7::new_uuid();
    sqlx::query("INSERT INTO positions(id,organization_id,name,code,description,sort_order,status) VALUES($1,$2,$3,$4,$5,$6,$7)")
        .bind(id).bind(org).bind(body.name.trim()).bind(&body.code).bind(&body.description).bind(body.sort_order).bind(&body.status).execute(&mut *tx).await.map_err(database_error)?;
    let after: Position =
        sqlx::query_as(&format!("SELECT {COLUMNS} FROM positions p WHERE p.id=$1"))
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
    audit_change(
        &mut tx,
        &actor,
        &headers,
        tenant,
        org,
        "CREATE_POSITION",
        &audit::change_detail("position", id, Value::Null, json!(after)),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!(after)))
}

async fn update(
    State(state): State<AppState>,
    actor: CurrentUser,
    headers: HeaderMap,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<PositionBody>,
) -> Result<Json<Value>, AppError> {
    validate(&body)?;
    let id = uuid7::parse_uuid(&id)?;
    let org = uuid7::parse_uuid(&body.organization_id)?;
    let mut tx = state.pool.begin().await?;
    if state.config.membership_relations_enabled {
        sqlx::query("SELECT lock_member_relation_writes()")
            .execute(&mut *tx)
            .await?;
    }
    let tenant = write_authority(&mut tx, &actor, org).await?;
    let before: Position = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM positions p WHERE p.id=$1 AND p.organization_id=$2 FOR UPDATE OF p"
    ))
    .bind(id)
    .bind(org)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::not_found("岗位不存在"))?;
    sqlx::query("UPDATE positions SET name=$2,code=$3,description=$4,sort_order=$5,status=$6,updated_at=now() WHERE id=$1")
        .bind(id).bind(body.name.trim()).bind(&body.code).bind(&body.description).bind(body.sort_order).bind(&body.status).execute(&mut *tx).await.map_err(database_error)?;
    let after: Position =
        sqlx::query_as(&format!("SELECT {COLUMNS} FROM positions p WHERE p.id=$1"))
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
    audit_change(
        &mut tx,
        &actor,
        &headers,
        tenant,
        org,
        "UPDATE_POSITION",
        &audit::change_detail("position", id, json!(before), json!(after)),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!(after)))
}

async fn delete(
    State(state): State<AppState>,
    actor: CurrentUser,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, AppError> {
    let id = uuid7::parse_uuid(&id)?;
    let org: Uuid = sqlx::query_scalar("SELECT organization_id FROM positions WHERE id=$1")
        .bind(id)
        .fetch_optional(&state.pool)
        .await?
        .ok_or_else(|| AppError::not_found("岗位不存在"))?;
    let mut tx = state.pool.begin().await?;
    if state.config.membership_relations_enabled {
        sqlx::query("SELECT lock_member_relation_writes()")
            .execute(&mut *tx)
            .await?;
    }
    let tenant = write_authority(&mut tx, &actor, org).await?;
    let before: Position = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM positions p WHERE p.id=$1 FOR UPDATE OF p"
    ))
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::not_found("岗位不存在"))?;
    // 锁取得后重新查询引用；等待期间可能已有员工完成岗位分配。
    let used: bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM membership_position_assignments a JOIN memberships m ON m.id=a.membership_id AND m.organization_id=a.organization_id WHERE a.position_id=$1 AND a.status='ENABLED' AND a.valid_from<=statement_timestamp() AND (a.valid_until IS NULL OR a.valid_until>statement_timestamp()) AND m.member_type='EMPLOYEE' AND m.status='ENABLED')")
        .bind(id).fetch_one(&mut *tx).await?;
    if used {
        return Err(AppError::conflict(
            "岗位仍有员工使用，请先调整员工岗位或停用岗位",
        ));
    }
    sqlx::query("DELETE FROM positions WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    audit_change(
        &mut tx,
        &actor,
        &headers,
        tenant,
        org,
        "DELETE_POSITION",
        &audit::change_detail("position", id, json!(before), Value::Null),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"ok":true})))
}

/// 所有员工写入入口共用校验；岗位按组织归属，停用岗位只允许原分配保持不变。
pub(crate) async fn validate_assignment(
    tx: &mut Transaction<'_, Postgres>,
    org: Uuid,
    position: &str,
    retained: Option<&str>,
) -> Result<(), AppError> {
    if position.is_empty() {
        return Ok(());
    }
    let status: Option<String> = sqlx::query_scalar(
        "SELECT status FROM positions WHERE organization_id=$1 AND name=$2 FOR SHARE",
    )
    .bind(org)
    .bind(position)
    .fetch_optional(&mut **tx)
    .await?;
    match status.as_deref() {
        Some("ENABLED") => Ok(()),
        Some("DISABLED") if retained == Some(position) => Ok(()),
        _ => Err(AppError::bad_request("请选择成员所属组织的已启用岗位")),
    }
}

#[cfg(test)]
#[path = "positions_tests.rs"]
mod tests;
