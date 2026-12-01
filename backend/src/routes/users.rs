use crate::util::uuid7::ParseUuid7;
use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::authorization;
use crate::error::AppError;
use crate::extractors::{ApiJson, CurrentUser};
use crate::identity_policy::MemberType;
use crate::membership_lifecycle::access;
use crate::notifications::system_in_tx;
use crate::routes::{page_json, paging};
use crate::state::AppState;
use crate::util::audit;

mod member_creation;
pub(super) mod remote;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/users/account-operations/{id}",
            get(remote::status).post(remote::recover),
        )
        .route("/api/users", get(list).post(create))
        .route("/api/users/{id}", put(update).delete(delete))
        .route("/api/users/{id}/status", put(update_status))
        .route("/api/users/batch-status", post(batch_status))
        .route("/api/users/{id}/reset-password", post(reset_password))
}

#[derive(sqlx::FromRow, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct UserListRow {
    id: Uuid,
    username: String,
    real_name: String,
    email: String,
    phone: String,
    gender: String,
    status: String,
    last_login_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    role_count: i64,
}

type UserMembershipRow = (
    Uuid,
    Uuid,
    String,
    Option<Uuid>,
    Option<String>,
    Uuid,
    String,
    String,
    i64,
);

/// Count active organization members, including assignments of ancestor-defined roles.
/// Expressions are fixed by the calling SQL adapters, never supplied by clients.
pub(super) fn active_role_member_count_sql(role: &str, scope: &str) -> String {
    format!(
        "(SELECT count(*) FROM membership_roles mr \
         JOIN memberships cm ON cm.id=mr.membership_id AND cm.organization_id=mr.organization_id \
           AND cm.member_type='EMPLOYEE' AND cm.status='ENABLED' \
         JOIN users cu ON cu.id=cm.user_id AND cu.status='ENABLED' \
         JOIN organizations co ON co.id=cm.organization_id AND co.tenant_id=mr.tenant_id \
         JOIN tenants ct ON ct.id=co.tenant_id AND ct.status='ENABLED' \
         JOIN roles cr ON cr.id=mr.role_id AND cr.status='ENABLED' \
         WHERE mr.role_id={role} AND mr.status='ENABLED' \
           AND mr.valid_from<=statement_timestamp() \
           AND (mr.valid_until IS NULL OR mr.valid_until>statement_timestamp()) \
           AND (ct.expires_at IS NULL OR ct.expires_at>statement_timestamp()) \
           AND org_chain_active(co.id) \
           AND (org_chain_expires_at(co.id) IS NULL OR org_chain_expires_at(co.id)>statement_timestamp()) \
           AND ({scope}::uuid[] IS NULL OR EXISTS(              WITH RECURSIVE scope_tree AS (                SELECT id FROM organizations WHERE id=ANY({scope}::uuid[])                UNION SELECT child.id FROM organizations child JOIN scope_tree parent ON child.parent_id=parent.id              ) SELECT 1 FROM scope_tree WHERE id=mr.organization_id)))"
    )
}

pub(super) async fn require_employee_permission_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
    permission: &str,
) -> Result<(), AppError> {
    let menus = authorization::context_menu_rows_in_tx(tx, actor, None).await?;
    if !authorization::permissions_of(&menus).contains(permission) {
        return Err(AppError::forbidden(format!("无操作权限: {permission}")));
    }
    Ok(())
}

/// Rebuild the managed subtree after lock waits and before commit. A stale
/// pre-transaction array cannot authorize an organization moved out of scope.
pub(crate) async fn require_scope_unchanged_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
    expected: Option<&[Uuid]>,
) -> Result<(), AppError> {
    authorization::require_employee_context_in_tx(tx, actor).await?;
    let platform: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM tenants t JOIN organizations o ON o.tenant_id=t.id \
         WHERE t.id=$1 AND o.id=$2 AND t.is_platform AND o.parent_id IS NULL)",
    )
    .bind(actor.tenant_id)
    .bind(actor.org_id)
    .fetch_one(&mut **tx)
    .await?;
    if platform && expected.is_none() {
        return Ok(());
    }
    if platform || expected.is_none() {
        return Err(AppError::conflict("组织管理范围已变更，请重新读取后重试"));
    }
    let mut current: Vec<Uuid> = sqlx::query_scalar(
        "WITH RECURSIVE scoped AS (SELECT id FROM organizations WHERE id=$1 AND tenant_id=$2 \
         UNION SELECT o.id FROM organizations o JOIN scoped s ON o.parent_id=s.id \
         WHERE o.tenant_id=$2) SELECT id FROM scoped ORDER BY id",
    )
    .bind(actor.org_id)
    .bind(actor.tenant_id)
    .fetch_all(&mut **tx)
    .await?;
    let mut expected = expected.unwrap_or_default().to_vec();
    current.sort_unstable();
    expected.sort_unstable();
    if current != expected {
        return Err(AppError::conflict("组织管理范围已变更，请重新读取后重试"));
    }
    Ok(())
}

/// 非平台根组织仅管理当前组织及其下级组织的成员。
async fn lock_global_user_mutation(
    state: &AppState,
    user: &CurrentUser,
    target: Uuid,
    tx: &mut Transaction<'_, Postgres>,
) -> Result<Vec<Uuid>, AppError> {
    let exists: Option<Uuid> = sqlx::query_scalar("SELECT id FROM users WHERE id = $1 FOR UPDATE")
        .bind(target)
        .fetch_optional(&mut **tx)
        .await?;
    if exists.is_none() {
        return Err(AppError::not_found("用户不存在"));
    }
    let tenants: Vec<Uuid> = sqlx::query_scalar(
        "SELECT DISTINCT o.tenant_id FROM memberships m \
         JOIN organizations o ON o.id = m.organization_id WHERE m.user_id = $1",
    )
    .bind(target)
    .fetch_all(&mut **tx)
    .await?;
    if let Some(org_ids) = state.scoped_org_ids(user).await? {
        let memberships: Vec<Uuid> =
            sqlx::query_scalar("SELECT organization_id FROM memberships WHERE user_id = $1")
                .bind(target)
                .fetch_all(&mut **tx)
                .await?;
        if !memberships.iter().any(|org| org_ids.contains(org)) {
            return Err(AppError::not_found("用户不存在"));
        }
        if memberships.iter().any(|org| !org_ids.contains(org)) {
            return Err(AppError::forbidden(
                "此账号还有管理范围外的成员关系，全局资料仅平台可修改",
            ));
        }
        let outside_roles: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM membership_roles mr JOIN roles r ON r.id=mr.role_id \
              JOIN memberships m ON m.id=mr.membership_id \
              WHERE m.user_id=$1 AND (NOT (r.organization_id=ANY($2)) OR NOT (mr.organization_id=ANY($2))))",
        )
        .bind(target)
        .bind(&org_ids)
        .fetch_one(&mut **tx)
        .await?;
        if outside_roles {
            return Err(AppError::forbidden(
                "此账号还有管理范围外的角色，全局资料仅平台可修改",
            ));
        }
    }
    Ok(tenants)
}

async fn system_recipient_contexts(
    tx: &mut Transaction<'_, Postgres>,
    target: Uuid,
    affected_tenants: &[Uuid],
) -> Result<Vec<(Uuid, Uuid, Uuid)>, AppError> {
    Ok(sqlx::query_as(
        "SELECT m.user_id, o.tenant_id, o.id \
         FROM memberships m \
         JOIN users u ON u.id = m.user_id \
         JOIN organizations o ON o.id = m.organization_id \
         JOIN tenants t ON t.id = o.tenant_id \
         WHERE m.user_id = $1 AND o.tenant_id = ANY($2) \
           AND u.status = 'ENABLED' AND t.status = 'ENABLED' \
           AND (t.expires_at IS NULL OR t.expires_at > now()) \
           AND org_chain_active(o.id) \
         ORDER BY o.tenant_id, o.id",
    )
    .bind(target)
    .bind(affected_tenants)
    .fetch_all(&mut **tx)
    .await?)
}

async fn user_summary_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    target: Uuid,
) -> Result<Value, AppError> {
    Ok(sqlx::query_scalar(
        "SELECT jsonb_build_object('username', username, 'realName', real_name, \
         'status', status, 'gender', gender, 'emailSet', COALESCE(email,'')<>'', \
         'phoneSet', COALESCE(phone,'')<>'', 'sessionVersion', session_version) \
         FROM users WHERE id=$1",
    )
    .bind(target)
    .fetch_one(&mut **tx)
    .await?)
}

async fn audit_user_change_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    headers: &HeaderMap,
    actor: &CurrentUser,
    target_tenants: &[Uuid],
    action: &'static str,
    detail: &str,
) -> Result<(), AppError> {
    let ip = audit::client_ip(headers);
    let ua = audit::ua_of(headers);
    if target_tenants.is_empty() {
        audit::write_in_tx(
            tx,
            audit::AuditInfo {
                user_id: Some(actor.user_id),
                username: &actor.username,
                tenant_id: None,
                organization_id: None,
                action,
                detail,
                ip: &ip,
                user_agent: &ua,
            },
        )
        .await?;
    } else {
        for tenant_id in target_tenants {
            audit::write_in_tx(
                tx,
                audit::AuditInfo {
                    user_id: Some(actor.user_id),
                    username: &actor.username,
                    tenant_id: Some(*tenant_id),
                    organization_id: None,
                    action,
                    detail,
                    ip: &ip,
                    user_agent: &ua,
                },
            )
            .await?;
        }
    }
    Ok(())
}

/// GET /api/users — 分页 + keyword/organizationId/tenantId 过滤
/// 除平台根组织外，仅返回当前组织及下级组织的用户与成员关系。
async fn list(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<Value>, AppError> {
    let (page, size, offset) = paging(&params);
    let kw = params.get("keyword").cloned().unwrap_or_default();
    let member_type = match params.get("memberType").map(String::as_str) {
        None => None,
        Some("EMPLOYEE") => Some(MemberType::Employee),
        Some("CUSTOMER") => Some(MemberType::Customer),
        _ => return Err(AppError::bad_request("成员类型仅支持 EMPLOYEE / CUSTOMER")),
    };
    let readable_types =
        access::readable_types(&state.context_permissions(&user).await?, member_type)?;
    let user_filter = crate::util::uuid7::optional_query(params.get("userId"))?;
    let org_filter = crate::util::uuid7::optional_query(params.get("organizationId"))?;
    let scoped_orgs = state.scoped_org_ids(&user).await?;
    if let Some(org) = org_filter {
        state.ensure_org_scope(&user, org, "组织").await?;
    }
    let requested_tenant = crate::util::uuid7::optional_query(params.get("tenantId"))?;
    let tenant_filter: Option<Uuid> = if scoped_orgs.is_none() {
        requested_tenant
    } else {
        Some(user.tenant_id)
    };

    let (mut tx, member_filter, read_proof) =
        access::member_read(&state, &user, "read", Some(&readable_types)).await?;
    let where_clause = format!("NOT EXISTS(SELECT 1 FROM identity_account_tombstones tomb WHERE tomb.user_id=u.id) AND ($1 = '' OR u.username ILIKE '%' || $1 || '%' OR u.real_name ILIKE '%' || $1 || '%' \
     OR u.email ILIKE '%' || $1 || '%' OR u.phone ILIKE '%' || $1 || '%') \
     AND EXISTS(SELECT 1 FROM memberships m JOIN organizations o ON o.id=m.organization_id \
       WHERE m.user_id=u.id AND m.member_type=ANY($5::text[]) AND ({member_filter}) \
       AND ($2::uuid IS NULL OR m.organization_id=$2) \
       AND ($3::uuid IS NULL OR o.tenant_id=$3) \
       AND ($4::uuid[] IS NULL OR m.organization_id=ANY($4))) AND ($6::uuid IS NULL OR u.id=$6)");

    let rows: Vec<UserListRow> = sqlx::query_as(&format!(
        "SELECT u.id, u.username, COALESCE(u.real_name,'') AS real_name, COALESCE(u.email,'') AS email, \
         COALESCE(u.phone,'') AS phone, COALESCE(u.gender,'UNKNOWN') AS gender, u.status, u.last_login_at, u.created_at, \
         (SELECT count(*) FROM membership_roles mr JOIN roles r ON r.id=mr.role_id \
          JOIN memberships m ON m.id=mr.membership_id JOIN organizations o ON o.id=m.organization_id \
          WHERE m.user_id=u.id AND m.member_type='EMPLOYEE' AND m.member_type=ANY($5::text[]) \
          AND ({member_filter}) AND mr.status='ENABLED' AND r.status='ENABLED' \
          AND mr.valid_from<=statement_timestamp() AND (mr.valid_until IS NULL OR mr.valid_until>statement_timestamp()) \
          AND ($2::uuid IS NULL OR m.organization_id=$2) AND ($3::uuid IS NULL OR o.tenant_id=$3) \
          AND ($4::uuid[] IS NULL OR m.organization_id=ANY($4))) AS role_count \
         FROM users u WHERE {where_clause} ORDER BY u.created_at, u.id LIMIT $7 OFFSET $8"
    ))
    .bind(&kw)
    .bind(org_filter)
    .bind(tenant_filter)
    .bind(&scoped_orgs)
    .bind(&readable_types)
    .bind(user_filter)
    .bind(size)
    .bind(offset)
    .fetch_all(&mut *tx)
    .await?;
    let total: i64 = sqlx::query_scalar(&format!(
        "SELECT count(*) FROM users u WHERE {where_clause}"
    ))
    .bind(&kw)
    .bind(org_filter)
    .bind(tenant_filter)
    .bind(&scoped_orgs)
    .bind(&readable_types)
    .bind(user_filter)
    .fetch_one(&mut *tx)
    .await?;

    let user_ids: Vec<Uuid> = rows.iter().map(|r| r.id).collect();
    let mut memberships_map: HashMap<Uuid, Vec<Value>> = HashMap::new();
    if !user_ids.is_empty() {
        let mrows: Vec<UserMembershipRow> = sqlx::query_as(&format!(
            "SELECT m.user_id, m.organization_id, o.name, \
             (SELECT md.department_id FROM membership_departments md WHERE md.membership_id=m.id AND md.organization_id=m.organization_id AND md.status='ENABLED' AND md.is_primary AND md.valid_from<=statement_timestamp() AND (md.valid_until IS NULL OR md.valid_until>statement_timestamp()) ORDER BY md.valid_from DESC,md.id LIMIT 1), \
             (SELECT d.name FROM membership_departments md JOIN departments d ON d.id=md.department_id AND d.organization_id=md.organization_id WHERE md.membership_id=m.id AND md.organization_id=m.organization_id AND md.status='ENABLED' AND md.is_primary AND md.valid_from<=statement_timestamp() AND (md.valid_until IS NULL OR md.valid_until>statement_timestamp()) ORDER BY md.valid_from DESC,md.id LIMIT 1), \
             m.id, m.member_type, m.status, m.identity_version \
             FROM memberships m JOIN organizations o ON o.id = m.organization_id \
             WHERE m.user_id = ANY($1) AND ($2::uuid IS NULL OR o.tenant_id = $2) \
             AND ($3::uuid[] IS NULL OR m.organization_id = ANY($3)) \
             AND m.member_type=ANY($4::text[]) AND ({member_filter}) \
             AND ($5::uuid IS NULL OR m.organization_id=$5)",
        ))
        .bind(&user_ids)
        .bind(tenant_filter)
        .bind(&scoped_orgs)
        .bind(&readable_types)
        .bind(org_filter)
        .fetch_all(&mut *tx)
        .await?;
        for (
            uid,
            org_id,
            org_name,
            dept_id,
            dept_name,
            membership_id,
            member_type,
            status,
            identity_version,
        ) in mrows
        {
            memberships_map.entry(uid).or_default().push(json!({
                "organizationId": org_id, "organizationName": org_name,
                "departmentId": dept_id, "departmentName": dept_name,
                "membershipId": membership_id, "memberType": member_type,
                "status": status, "identityVersion": identity_version,
            }));
        }
    }
    tx.commit().await?;
    crate::permission_evaluation::revalidate(&state, &read_proof).await?;
    let records: Vec<Value> = rows
        .iter()
        .map(|r| {
            let mut v = serde_json::to_value(r).unwrap_or_default();
            v["memberships"] = json!(memberships_map.get(&r.id).cloned().unwrap_or_default());
            v
        })
        .collect();
    Ok(Json(page_json(records, total, page, size)))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UserBody {
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    real_name: String,
    #[serde(default)]
    email: String,
    #[serde(default)]
    phone: String,
    #[serde(default = "default_gender")]
    gender: String,
    #[serde(default)]
    membership: Option<crate::membership_lifecycle::NewAccountMembership>,
}

fn default_gender() -> String {
    "UNKNOWN".into()
}

fn parse_gender(g: &str) -> Result<String, AppError> {
    match g {
        "MALE" | "FEMALE" | "UNKNOWN" => Ok(g.to_string()),
        _ => Err(AppError::bad_request("性别仅支持 MALE / FEMALE / UNKNOWN")),
    }
}

async fn creation_permission(
    state: &AppState,
    user: &CurrentUser,
    body: &UserBody,
) -> Result<&'static str, AppError> {
    if let Some(membership) = &body.membership {
        return Ok(access::permission(membership.member_type, true));
    }
    if state.is_platform_context(user).await? {
        Ok(access::ACCOUNT_WRITE)
    } else {
        Ok(access::permission(MemberType::Employee, true))
    }
}

/// POST /api/users — 租户管理员创建的账号直接加入当前组织
async fn create(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    ApiJson(body): ApiJson<UserBody>,
) -> Result<Json<Value>, AppError> {
    let permission = creation_permission(&state, &user, &body).await?;
    state.require(&user, permission).await?;
    if let Some(result) = member_creation::try_bind_existing(&state, &user, &headers, &body).await?
    {
        return Ok(Json(result));
    }
    let username = body.username.trim().to_string();
    if username.is_empty() {
        return Err(AppError::bad_request("用户名不能为空"));
    }
    if body.membership.is_some() && body.real_name.trim().is_empty() {
        return Err(AppError::bad_request("新账号请填写姓名"));
    }
    state.accounts.validate_password(&body.password)?;
    let gender = parse_gender(&body.gender)?;
    if body.membership.is_some() || state.scoped_org_ids(&user).await?.is_some() {
        crate::membership_lifecycle::validate_member_phone(&body.phone)?;
    }
    if state.remote_accounts.is_some() {
        return remote::create(&state, &headers, &user, &username, &body, &gender)
            .await
            .map(Json);
    }
    let password = state.accounts.prepare_password(&body.password).await?;
    let platform = state.scoped_org_ids(&user).await?.is_none();
    let implicit_membership = (!platform && body.membership.is_none()).then(|| {
        crate::membership_lifecycle::NewAccountMembership {
            organization_id: user.org_id,
            member_type: MemberType::Employee,
            reason: "管理员创建员工账号".into(),
        }
    });
    let welcome_title = if platform || body.membership.is_some() {
        None
    } else {
        let branding = crate::platform_settings::load_branding(&state.pool).await?;
        Some(format!("欢迎加入 {}", branding.platform_name))
    };
    let mut tx = state.pool.begin().await?;
    access::require_in_tx(&mut tx, &user, permission).await?;
    if permission == access::ACCOUNT_WRITE {
        access::require_account_in_tx(&mut tx, &user, permission).await?;
    }
    if let Some(input) = body.membership.as_ref().or(implicit_membership.as_ref()) {
        crate::membership_lifecycle::validate_new_account_membership(&state, &user, &mut tx, input)
            .await?;
    }
    let created = {
        let mut accounts = crate::authentication::PostgresAccountTransaction::new(&mut tx);
        state
            .accounts
            .create(
                &mut accounts,
                crate::platform_accounts::NewAccount {
                    id: crate::util::uuid7::new_uuid(),
                    username: &username,
                    real_name: &body.real_name,
                    email: &body.email,
                    phone: &body.phone,
                    gender: &gender,
                },
                &password,
            )
            .await?
    };
    let row = (created.id, created.username);
    if let Some(input) = &body.membership {
        sqlx::query(
            "INSERT INTO memberships (id,user_id,organization_id,member_type) VALUES($1,$2,$3,$4)",
        )
        .bind(crate::util::uuid7::new_uuid())
        .bind(row.0)
        .bind(input.organization_id)
        .bind(input.member_type.as_str())
        .execute(&mut *tx)
        .await?;
    }
    if let Some(welcome_title) = welcome_title {
        sqlx::query("INSERT INTO memberships (user_id, organization_id, member_type, id) VALUES ($1, $2, 'EMPLOYEE', $3)")
            .bind(row.0)
            .bind(user.org_id)
            .bind(crate::util::uuid7::new_uuid())
            .execute(&mut *tx)
            .await?;
        system_in_tx(
            &mut tx,
            &[(row.0, user.tenant_id, user.org_id)],
            "INFO",
            &welcome_title,
            &format!(
                "管理员为您创建了账号「{}」。首次登录后建议前往个人中心修改初始密码。",
                username
            ),
            "/profile",
        )
        .await?;
    }
    let ip = audit::client_ip(&headers);
    let ua = audit::ua_of(&headers);
    let after = user_summary_in_tx(&mut tx, row.0).await?;
    audit::write_in_tx(
        &mut tx,
        audit::AuditInfo {
            user_id: Some(user.user_id),
            username: &user.username,
            tenant_id: Some(user.tenant_id),
            organization_id: Some(user.org_id),
            action: "CREATE_USER",
            detail: &audit::change_detail("user", row.0, Value::Null, after),
            ip: &ip,
            user_agent: &ua,
        },
    )
    .await?;
    if let Some(input) = body.membership.as_ref().or(implicit_membership.as_ref()) {
        crate::membership_lifecycle::validate_new_account_membership(&state, &user, &mut tx, input)
            .await?;
    }
    access::require_in_tx(&mut tx, &user, permission).await?;
    if permission == access::ACCOUNT_WRITE {
        access::require_account_in_tx(&mut tx, &user, permission).await?;
    }
    tx.commit().await?;
    Ok(Json(json!({"id": row.0, "username": row.1})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UserUpdate {
    #[serde(default)]
    real_name: Option<String>,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    phone: Option<String>,
    #[serde(default)]
    gender: Option<String>,
}

/// PUT /api/users/{id}
async fn update(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<UserUpdate>,
) -> Result<Json<Value>, AppError> {
    state.require_platform(&user).await?;
    state.require(&user, access::ACCOUNT_WRITE).await?;
    let id: Uuid = id
        .parse_uuid7()
        .map_err(|_| AppError::bad_request("ID 格式错误"))?;
    if let Some(g) = &body.gender {
        parse_gender(g)?;
    }
    if state.remote_accounts.is_some() {
        return remote::mutate(&state,&headers,&user,id,"UPDATE_PROFILE",json!({"realName":body.real_name,"email":body.email,"phone":body.phone,"gender":body.gender}),None).await.map(Json);
    }
    let mut tx = state.pool.begin().await?;
    access::require_account_in_tx(&mut tx, &user, access::ACCOUNT_WRITE).await?;
    let target_tenants = lock_global_user_mutation(&state, &user, id, &mut tx).await?;
    let before = user_summary_in_tx(&mut tx, id).await?;
    let (real_name, email, phone, gender): (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    ) = sqlx::query_as("SELECT real_name, email, phone, gender FROM users WHERE id=$1")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    let changed_fields: Vec<&str> = [
        (
            "realName",
            body.real_name
                .as_ref()
                .is_some_and(|value| Some(value) != real_name.as_ref()),
        ),
        (
            "email",
            body.email
                .as_ref()
                .is_some_and(|value| Some(value) != email.as_ref()),
        ),
        (
            "phone",
            body.phone
                .as_ref()
                .is_some_and(|value| Some(value) != phone.as_ref()),
        ),
        (
            "gender",
            body.gender
                .as_ref()
                .is_some_and(|value| Some(value) != gender.as_ref()),
        ),
    ]
    .into_iter()
    .filter_map(|(field, changed)| changed.then_some(field))
    .collect();
    let _: (String,) = sqlx::query_as(
        "UPDATE users SET real_name = COALESCE($2, real_name), email = COALESCE($3, email), \
         phone = COALESCE($4, phone), gender = COALESCE($5, gender), updated_at = now() \
         WHERE id = $1 RETURNING username",
    )
    .bind(id)
    .bind(&body.real_name)
    .bind(&body.email)
    .bind(&body.phone)
    .bind(&body.gender)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::not_found("用户不存在"))?;
    if !changed_fields.is_empty() {
        let mut after = user_summary_in_tx(&mut tx, id).await?;
        after["updatedFields"] = json!(changed_fields);
        audit_user_change_in_tx(
            &mut tx,
            &headers,
            &user,
            &target_tenants,
            "UPDATE_USER",
            &audit::change_detail("user", id, before, after),
        )
        .await?;
    }
    access::require_account_in_tx(&mut tx, &user, access::ACCOUNT_WRITE).await?;
    tx.commit().await?;
    Ok(Json(json!({"ok": true})))
}

/// DELETE /api/users/{id}
async fn delete(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, AppError> {
    state.require_platform(&user).await?;
    state.require(&user, access::ACCOUNT_WRITE).await?;
    let id: Uuid = id
        .parse_uuid7()
        .map_err(|_| AppError::bad_request("ID 格式错误"))?;
    if id == user.user_id {
        return Err(AppError::bad_request("不能删除当前登录用户"));
    }
    if state.remote_accounts.is_some() {
        return remote::mutate(&state, &headers, &user, id, "RETIRE", json!({}), None)
            .await
            .map(Json);
    }
    let mut tx = state.pool.begin().await?;
    access::require_account_in_tx(&mut tx, &user, access::ACCOUNT_WRITE).await?;
    let target_tenants = lock_global_user_mutation(&state, &user, id, &mut tx).await?;
    let before = user_summary_in_tx(&mut tx, id).await?;
    let _: (String,) = sqlx::query_as("DELETE FROM users WHERE id = $1 RETURNING username")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::not_found("用户不存在"))?;
    audit_user_change_in_tx(
        &mut tx,
        &headers,
        &user,
        &target_tenants,
        "DELETE_USER",
        &audit::change_detail("user", id, before, Value::Null),
    )
    .await?;
    access::require_account_in_tx(&mut tx, &user, access::ACCOUNT_WRITE).await?;
    tx.commit().await?;
    state.invalidate_perm_cache();
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct StatusBody {
    status: String,
}

/// PUT /api/users/{id}/status
async fn update_status(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<StatusBody>,
) -> Result<Json<Value>, AppError> {
    state.require_platform(&user).await?;
    state.require(&user, access::ACCOUNT_WRITE).await?;
    if !["ENABLED", "DISABLED"].contains(&body.status.as_str()) {
        return Err(AppError::bad_request("状态仅支持 ENABLED / DISABLED"));
    }
    let id: Uuid = id
        .parse_uuid7()
        .map_err(|_| AppError::bad_request("ID 格式错误"))?;
    if id == user.user_id && body.status == "DISABLED" {
        return Err(AppError::bad_request("不能禁用当前登录用户"));
    }
    if state.remote_accounts.is_some() {
        return remote::mutate(
            &state,
            &headers,
            &user,
            id,
            "SET_STATUS",
            json!({"status":body.status}),
            None,
        )
        .await
        .map(Json);
    }
    let mut tx = state.pool.begin().await?;
    access::require_account_in_tx(&mut tx, &user, access::ACCOUNT_WRITE).await?;
    let target_tenants = lock_global_user_mutation(&state, &user, id, &mut tx).await?;
    let before = user_summary_in_tx(&mut tx, id).await?;
    let changed = {
        let mut accounts = crate::authentication::PostgresAccountTransaction::new(&mut tx);
        state
            .accounts
            .set_status(&mut accounts, id, &body.status)
            .await?
    };
    if !changed {
        return Err(AppError::not_found("用户不存在"));
    }
    let after = user_summary_in_tx(&mut tx, id).await?;
    if before != after {
        audit_user_change_in_tx(
            &mut tx,
            &headers,
            &user,
            &target_tenants,
            "UPDATE_USER",
            &audit::change_detail("user", id, before, after),
        )
        .await?;
    }
    access::require_account_in_tx(&mut tx, &user, access::ACCOUNT_WRITE).await?;
    tx.commit().await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BatchStatusBody {
    #[serde(deserialize_with = "crate::util::uuid7::deserialize_vec")]
    user_ids: Vec<Uuid>,
    status: String,
}

/// POST /api/users/batch-status — 批量启用/禁用
///
/// 与单条 PUT /{id}/status 行为一致(相同权限点 + 相同 UPDATE 语句), 差异:
/// - 服务端自我防护: 当前登录用户自身 id 无条件跳过(计入 skipped, 不计成败)
/// - 重复 id 去重(保序)后只执行一次
/// - 不存在的 id 计入 failed, 成功的计入 succeeded, 经响应逐类传达
/// - 上限 100 个 id, 超出 BAD_REQUEST(防误操作)
///
/// 事务性: 每个用户的 UPDATE 与审计使用独立事务，不包整体事务。部分成功/部分失败
/// 是可接受的(语义由响应 succeeded/failed/skipped 传达), 且避免单行异常回滚拖垮整批;
/// 仅数据库级错误(连接等)才中断后续行并向上返回 500。
async fn batch_status(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    ApiJson(body): ApiJson<BatchStatusBody>,
) -> Result<Json<Value>, AppError> {
    state.require_platform(&user).await?;
    state.require(&user, access::ACCOUNT_WRITE).await?;
    if !["ENABLED", "DISABLED"].contains(&body.status.as_str()) {
        return Err(AppError::bad_request("状态仅支持 ENABLED / DISABLED"));
    }
    if body.user_ids.is_empty() || body.user_ids.len() > 100 {
        return Err(AppError::bad_request("userIds 数量必须在 1 到 100 之间"));
    }
    // 去重(保序) + 过滤自身(防止把自己禁用/启用, 计入 skipped)
    // 跨租户目标和共享账号直接计入 failed, 不执行不中断整批
    let mut seen = std::collections::HashSet::new();
    let (mut targets, mut skipped, mut failed): (Vec<Uuid>, Vec<Uuid>, Vec<Uuid>) =
        (Vec::new(), Vec::new(), Vec::new());
    for id in body.user_ids {
        if !seen.insert(id) {
            continue;
        }
        if id == user.user_id {
            skipped.push(id);
        } else {
            targets.push(id);
        }
    }
    let mut succeeded: Vec<Uuid> = Vec::new();
    for id in &targets {
        if state.remote_accounts.is_some() {
            match remote::mutate(
                &state,
                &headers,
                &user,
                *id,
                "SET_STATUS",
                json!({"status":body.status}),
                None,
            )
            .await
            {
                Ok(_) => succeeded.push(*id),
                Err(AppError::NotFound(_)) | Err(AppError::Forbidden(_)) => failed.push(*id),
                Err(error) => return Err(error),
            }
            continue;
        }
        let mut tx = state.pool.begin().await?;
        access::require_account_in_tx(&mut tx, &user, access::ACCOUNT_WRITE).await?;
        let target_tenants = match lock_global_user_mutation(&state, &user, *id, &mut tx).await {
            Ok(tenants) => tenants,
            Err(AppError::NotFound(_)) | Err(AppError::Forbidden(_)) => {
                failed.push(*id);
                continue;
            }
            Err(error) => return Err(error),
        };
        let before = user_summary_in_tx(&mut tx, *id).await?;
        let changed = {
            let mut accounts = crate::authentication::PostgresAccountTransaction::new(&mut tx);
            state
                .accounts
                .set_status(&mut accounts, *id, &body.status)
                .await?
        };
        if changed {
            let after = user_summary_in_tx(&mut tx, *id).await?;
            if before != after {
                audit_user_change_in_tx(
                    &mut tx,
                    &headers,
                    &user,
                    &target_tenants,
                    "UPDATE_USER",
                    &audit::change_detail("user", *id, before, after),
                )
                .await?;
            }
            access::require_account_in_tx(&mut tx, &user, access::ACCOUNT_WRITE).await?;
            tx.commit().await?;
            succeeded.push(*id);
        } else {
            failed.push(*id);
        }
    }
    Ok(Json(
        json!({ "succeeded": succeeded, "failed": failed, "skipped": skipped }),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResetPasswordBody {
    new_password: String,
}

/// POST /api/users/{id}/reset-password
async fn reset_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<ResetPasswordBody>,
) -> Result<Json<Value>, AppError> {
    state.require_platform(&user).await?;
    state.require(&user, access::PASSWORD_RESET).await?;
    state.accounts.validate_password(&body.new_password)?;
    let id: Uuid = id
        .parse_uuid7()
        .map_err(|_| AppError::bad_request("ID 格式错误"))?;
    if id == user.user_id {
        return Err(AppError::bad_request("修改本人密码请使用个人中心"));
    }
    if state.remote_accounts.is_some() {
        return remote::mutate(
            &state,
            &headers,
            &user,
            id,
            "RESET_PASSWORD",
            json!({"newPassword":body.new_password}),
            None,
        )
        .await
        .map(Json);
    }
    let password = state.accounts.prepare_password(&body.new_password).await?;
    let mut tx = state.pool.begin().await?;
    access::require_account_in_tx(&mut tx, &user, access::PASSWORD_RESET).await?;
    let target_tenants = lock_global_user_mutation(&state, &user, id, &mut tx).await?;
    let before = user_summary_in_tx(&mut tx, id).await?;
    let change = {
        let mut accounts = crate::authentication::PostgresAccountTransaction::new(&mut tx);
        state
            .accounts
            .replace_password(&mut accounts, id, &password, None)
            .await?
    };
    let contexts = system_recipient_contexts(&mut tx, id, &target_tenants).await?;
    system_in_tx(
        &mut tx,
        &contexts,
        "SECURITY",
        "密码已被管理员重置",
        &format!(
            "管理员 {} 刚刚重置了您的登录密码。若非您本人申请,请立即联系平台管理员。",
            user.username
        ),
        "/profile",
    )
    .await?;
    let mut after = user_summary_in_tx(&mut tx, id).await?;
    after["passwordChanged"] = json!(true);
    after["revokedSessions"] = json!(change.revoked_sessions);
    audit_user_change_in_tx(
        &mut tx,
        &headers,
        &user,
        &target_tenants,
        "RESET_PASSWORD",
        &audit::change_detail("user", id, before, after),
    )
    .await?;
    access::require_account_in_tx(&mut tx, &user, access::PASSWORD_RESET).await?;
    tx.commit().await?;
    Ok(Json(json!({"ok": true})))
}
