use std::collections::HashSet;

use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::error::AppError;
use crate::extractors::CurrentUser;
use crate::state::ORG_ANCESTORS_SQL;
use crate::util::tree;

type MenuRow = (
    Uuid,
    Option<Uuid>,
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    i32,
    bool,
    DateTime<Utc>,
);

/// Fresh employee proof for the one context selected by the current session.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct FreshEmployee {
    pub(crate) membership_id: Uuid,
    pub(crate) identity_version: i64,
    pub(crate) account_version: i64,
    pub(crate) is_super_admin: bool,
}

#[derive(sqlx::FromRow)]
struct ContextIdentity {
    membership_id: Uuid,
    member_type: String,
    identity_version: i64,
    account_version: i64,
    is_super_admin: bool,
}

pub(crate) async fn require_employee_context(
    pool: &PgPool,
    actor: &CurrentUser,
) -> Result<FreshEmployee, AppError> {
    let mut connection = pool.acquire().await.map_err(|_| AppError::Unavailable)?;
    employee_context(&mut connection, actor).await
}

/// Recheck inside the caller's existing transaction after its ordered locks.
/// This helper deliberately adds no locks or alternate transaction snapshot.
pub(crate) async fn require_employee_context_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
) -> Result<FreshEmployee, AppError> {
    employee_context(tx.as_mut(), actor).await
}

async fn employee_context(
    connection: &mut PgConnection,
    actor: &CurrentUser,
) -> Result<FreshEmployee, AppError> {
    let identity: Option<ContextIdentity> = sqlx::query_as(
        "SELECT s.membership_id,s.member_type,s.identity_version,s.account_version,u.is_super_admin \
         FROM platform_sessions s JOIN users u ON u.id=s.user_id \
         WHERE s.id=$1 AND s.user_id=$2 AND s.tenant_id=$3 AND s.organization_id=$4 \
         AND platform_session_active(s.id)",
    ).bind(actor.session_id).bind(actor.user_id).bind(actor.tenant_id).bind(actor.org_id)
        .fetch_optional(connection).await.map_err(|_| AppError::Unavailable)?;
    let identity = identity.ok_or_else(|| AppError::unauthorized("当前成员会话已失效"))?;
    if identity.member_type != "EMPLOYEE" {
        return Err(AppError::forbidden("当前成员身份不是员工"));
    }
    Ok(FreshEmployee {
        membership_id: identity.membership_id,
        identity_version: identity.identity_version,
        account_version: identity.account_version,
        is_super_admin: identity.is_super_admin,
    })
}

/// 菜单与受保护接口共用成员角色、个人排除及功能依赖求值。
pub(crate) async fn context_menu_rows(
    state: &crate::state::AppState,
    actor: &CurrentUser,
    app_id: Option<Uuid>,
) -> Result<Vec<Value>, AppError> {
    let mut tx = state.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let rows = context_menu_rows_in_tx(&mut tx, actor, app_id).await?;
    tx.commit().await?;
    Ok(rows)
}

/// 复用调用方事务；菜单投影和权威求值均不能另开连接。
pub(crate) async fn context_menu_rows_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
    app_id: Option<Uuid>,
) -> Result<Vec<Value>, AppError> {
    use crate::permission_evaluation::{binding_in_tx, load_functions_in_tx, Principal};

    let proof = require_employee_context_in_tx(tx, actor).await?;
    let binding = binding_in_tx(tx, actor).await?;
    if proof.membership_id != binding.member
        || proof.identity_version != binding.identity_version
        || proof.account_version != binding.account_version
    {
        return Err(AppError::unauthorized("员工身份已在授权计算期间变更"));
    }
    let apps = match app_id {
        Some(app) => vec![app],
        None => {
            sqlx::query_scalar::<_, Uuid>(
                "SELECT a.id FROM applications a \
             JOIN tenant_applications ta ON ta.application_id=a.id AND ta.tenant_id=$1 \
             JOIN organization_applications oa ON oa.application_id=a.id AND oa.organization_id=$2 \
             WHERE a.status='ENABLED' AND 'EMPLOYEE'=ANY(a.allowed_member_types) ORDER BY a.id",
            )
            .bind(actor.tenant_id)
            .bind(actor.org_id)
            .fetch_all(&mut **tx)
            .await?
        }
    };
    let mut rows = Vec::new();
    let mut versions = Vec::new();
    for app in apps {
        let evaluation = load_functions_in_tx(tx, Principal::Employee(binding), app).await?;
        let allowed = evaluation.allowed_functions();
        let app_rows: Vec<MenuRow> = sqlx::query_as(&effective_menu_sql())
            .bind(actor.org_id)
            .bind(actor.user_id)
            .bind(actor.tenant_id)
            .bind(Some(app))
            .fetch_all(&mut **tx)
            .await?;
        rows.extend(
            app_rows
                .into_iter()
                .filter(|row| row.6.is_empty() || allowed.contains(&row.6)),
        );
        versions.push((
            app,
            evaluation.version().to_owned(),
            evaluation.expires_at(),
        ));
    }
    // READ COMMITTED 写事务也要拒绝投影期间发生的授权修订与时间失效。
    for (app, version, expires_at) in versions {
        let current = load_functions_in_tx(tx, Principal::Employee(binding), app).await?;
        if current.version() != version
            || Utc::now() >= expires_at
            || Utc::now() >= current.expires_at()
        {
            return Err(AppError::forbidden("授权结果已在菜单计算期间变更或过期"));
        }
    }
    if require_employee_context_in_tx(tx, actor).await? != proof {
        return Err(AppError::unauthorized("员工身份已在授权计算期间变更"));
    }
    rows.sort_by_key(|row| (row.9, row.11, row.0));
    Ok(rows_to_json(rows))
}

/// Employee role projection for an already authenticated subject lookup.
/// Request authorization uses `context_menu_rows` to prove the selected session.
pub async fn effective_menu_rows(
    pool: &PgPool,
    user_id: Uuid,
    tenant_id: Uuid,
    org_id: Uuid,
    app_id: Option<Uuid>,
) -> Result<Vec<Value>, AppError> {
    let sql = effective_menu_sql();
    let rows: Vec<MenuRow> = sqlx::query_as(&sql)
        .bind(org_id)
        .bind(user_id)
        .bind(tenant_id)
        .bind(app_id)
        .fetch_all(pool)
        .await?;
    Ok(rows_to_json(rows))
}

/// 租户、组织及应用授权的菜单上限，仅供授权管理使用。
/// 运行时必须通过 context_menu_rows 再执行成员角色与个人排除过滤。
pub async fn granted_menu_rows(
    pool: &PgPool,
    tenant_id: Uuid,
    org_id: Uuid,
    app_id: Option<Uuid>,
) -> Result<Vec<Value>, AppError> {
    let rows: Vec<MenuRow> = sqlx::query_as(&granted_menu_sql())
        .bind(tenant_id)
        .bind(org_id)
        .bind(app_id)
        .fetch_all(pool)
        .await?;
    Ok(rows_to_json(rows))
}

fn rows_to_json(rows: Vec<MenuRow>) -> Vec<Value> {
    rows.into_iter()
        .map(
            |(
                id,
                parent,
                mtype,
                title,
                path,
                icon,
                permission,
                link_url,
                link_target,
                sort,
                visible,
                _,
            )| {
                json!({
                    "id": id, "parentId": parent, "type": mtype, "title": title,
                    "path": path, "icon": icon, "permission": permission,
                    "linkUrl": link_url, "linkTarget": link_target,
                    "sortOrder": sort, "visible": visible,
                })
            },
        )
        .collect()
}

pub fn permissions_of(rows: &[Value]) -> HashSet<String> {
    rows.iter()
        .filter_map(|row| row["permission"].as_str())
        .filter(|code| !code.is_empty())
        .map(str::to_owned)
        .collect()
}

pub fn menu_tree(rows: Vec<Value>) -> Vec<Value> {
    tree::build_tree(rows)
}

pub(crate) fn effective_menu_sql() -> String {
    let grant_guard = crate::grant_policy::menu_guard("$1", "m.id");
    format!(
        "{ORG_ANCESTORS_SQL} SELECT DISTINCT m.id, m.parent_id, m.type, m.title, \
         COALESCE(m.path,''), COALESCE(m.icon,''), COALESCE(m.permission,''), \
         m.link_url, m.link_target, m.sort_order, m.visible, m.created_at \
         FROM menus m \
         JOIN role_menus rm ON rm.menu_id = m.id \
         JOIN roles r ON r.id = rm.role_id AND r.status = 'ENABLED' AND r.tenant_id=$3 \
         JOIN anc ON anc.id = r.organization_id \
          JOIN membership_roles mr ON mr.role_id=r.id AND mr.organization_id=$1 AND mr.tenant_id=$3 \
          JOIN memberships employee ON employee.id=mr.membership_id AND employee.user_id=$2 \
            AND employee.organization_id=$1 \
            AND employee.member_type='EMPLOYEE' AND employee.status='ENABLED' \
         JOIN tenant_menus tm ON tm.menu_id = m.id AND tm.tenant_id = $3 \
         JOIN organization_menus om ON om.menu_id = m.id AND om.organization_id = $1 \
         JOIN tenant_applications ta ON ta.application_id = m.application_id AND ta.tenant_id = $3 \
         JOIN organization_applications oa ON oa.application_id = m.application_id AND oa.organization_id = $1 \
         JOIN applications app ON app.id = m.application_id AND app.status = 'ENABLED' \
         WHERE m.status = 'ENABLED' AND ($4::uuid IS NULL OR m.application_id = $4) AND ({grant_guard}) \
         AND 'EMPLOYEE'=ANY(app.allowed_member_types) \
          AND mr.status='ENABLED' AND mr.valid_from<=statement_timestamp() \
          AND (mr.valid_until IS NULL OR mr.valid_until>statement_timestamp()) \
         AND EXISTS(SELECT 1 FROM memberships employee JOIN users subject ON subject.id=employee.user_id \
           JOIN organizations selected ON selected.id=employee.organization_id AND selected.tenant_id=$3 \
           JOIN tenants tenant ON tenant.id=selected.tenant_id \
           WHERE employee.user_id=$2 AND employee.organization_id=$1 AND employee.member_type='EMPLOYEE' \
           AND employee.status='ENABLED' AND subject.status='ENABLED' AND tenant.status='ENABLED' \
           AND (tenant.expires_at IS NULL OR tenant.expires_at>clock_timestamp()) \
           AND org_chain_active(selected.id)) \
         ORDER BY m.sort_order, m.created_at"
    )
}

pub(crate) fn granted_menu_sql() -> String {
    let grant_guard = crate::grant_policy::menu_guard("$2", "m.id");
    format!("SELECT DISTINCT m.id, m.parent_id, m.type, m.title, COALESCE(m.path,''), \
         COALESCE(m.icon,''), COALESCE(m.permission,''), m.link_url, m.link_target, \
         m.sort_order, m.visible, m.created_at FROM menus m \
         JOIN applications app ON app.id = m.application_id AND app.status = 'ENABLED' \
         JOIN organizations org ON org.id = $2 AND org.tenant_id = $1 \
         JOIN tenant_applications ta ON ta.application_id = app.id AND ta.tenant_id = $1 \
         JOIN organization_applications oa ON oa.application_id = app.id AND oa.organization_id = $2 \
         JOIN tenant_menus tm ON tm.menu_id = m.id AND tm.tenant_id = $1 \
         JOIN organization_menus om ON om.menu_id = m.id AND om.organization_id = $2 \
         WHERE m.status = 'ENABLED' AND ($3::uuid IS NULL OR m.application_id = $3) AND ({grant_guard}) \
         AND 'EMPLOYEE'=ANY(app.allowed_member_types) \
         ORDER BY m.sort_order, m.created_at")
}
