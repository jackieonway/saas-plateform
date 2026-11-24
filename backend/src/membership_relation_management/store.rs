use crate::error::AppError;
use chrono::{DateTime, Utc};
use saas_platform_backend::membership_relations::{Snapshot, Target};
use serde_json::{json, Value};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

pub(super) struct Member {
    pub target: Target,
    pub user_id: Uuid,
    pub identity: i64,
    pub revision: i64,
}
pub(super) async fn locate(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
) -> Result<Member, AppError> {
    let row:Option<(Uuid,Uuid,Uuid,i64,i64)>=sqlx::query_as("SELECT m.user_id,m.organization_id,o.tenant_id,m.identity_version,m.relationship_version FROM memberships m JOIN users u ON u.id=m.user_id JOIN organizations o ON o.id=m.organization_id JOIN tenants t ON t.id=o.tenant_id WHERE m.id=$1 AND m.member_type='EMPLOYEE' AND m.status='ENABLED' AND u.status='ENABLED' AND t.status='ENABLED' AND (t.expires_at IS NULL OR t.expires_at>clock_timestamp()) AND org_chain_active(o.id) AND (org_chain_expires_at(o.id) IS NULL OR org_chain_expires_at(o.id)>clock_timestamp())")
        .bind(id).fetch_optional(&mut **tx).await?;
    let (user, org, tenant, identity, revision) =
        row.ok_or_else(|| AppError::not_found("有效员工成员不存在"))?;
    Ok(Member {
        target: Target {
            tenant_id: tenant,
            organization_id: org,
            membership_id: id,
        },
        user_id: user,
        identity,
        revision,
    })
}
pub(super) async fn begin(pool: &sqlx::PgPool) -> Result<Transaction<'_, Postgres>, AppError> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET LOCAL lock_timeout='3s'")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SELECT lock_member_relation_writes()")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}
pub(super) async fn locks(
    tx: &mut Transaction<'_, Postgres>,
    actor_user: Uuid,
    actor_member: Uuid,
    target: &Member,
    session: Uuid,
) -> Result<(), AppError> {
    let mut users = vec![actor_user, target.user_id];
    users.sort();
    users.dedup();
    sqlx::query("SELECT id FROM users WHERE id=ANY($1) ORDER BY id FOR SHARE")
        .bind(users)
        .execute(&mut **tx)
        .await?;
    let mut members = vec![actor_member, target.target.membership_id];
    members.sort();
    members.dedup();
    sqlx::query("SELECT id FROM memberships WHERE id=ANY($1) ORDER BY id FOR NO KEY UPDATE")
        .bind(members)
        .execute(&mut **tx)
        .await?;
    sqlx::query("SELECT id FROM platform_sessions WHERE id=$1 FOR SHARE")
        .bind(session)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
pub(super) async fn catalog(
    tx: &mut Transaction<'_, Postgres>,
    member: &Member,
) -> Result<Value, AppError> {
    Ok(sqlx::query_scalar("WITH RECURSIVE ancestors AS (SELECT id,parent_id FROM organizations WHERE id=$1 UNION SELECT o.id,o.parent_id FROM organizations o JOIN ancestors c ON o.id=c.parent_id) SELECT jsonb_build_object(\
        'departments',COALESCE((SELECT jsonb_agg(jsonb_build_object('id',d.id,'name',d.name,'parentId',d.parent_id,'status',d.status,'eligible',department_chain_enabled(d.id)) ORDER BY d.id) FROM departments d WHERE d.organization_id=$1),'[]'::jsonb),\
        'positions',COALESCE((SELECT jsonb_agg(jsonb_build_object('id',id,'name',name,'code',code,'status',status,'eligible',status='ENABLED') ORDER BY id) FROM positions WHERE organization_id=$1),'[]'::jsonb),\
        'roles',COALESCE((SELECT jsonb_agg(jsonb_build_object('id',r.id,'name',r.name,'status',r.status,'builtIn',r.built_in,'eligible',r.status='ENABLED','menuIds',COALESCE((SELECT jsonb_agg(menu_id ORDER BY menu_id) FROM role_menus WHERE role_id=r.id),'[]'::jsonb)) ORDER BY r.id) FROM roles r WHERE r.organization_id IN(SELECT id FROM ancestors) AND r.tenant_id=$2),'[]'::jsonb),\
        'organizations',COALESCE((SELECT jsonb_agg(to_jsonb(o) ORDER BY o.id) FROM organizations o WHERE o.id IN(SELECT id FROM ancestors)),'[]'::jsonb),\
        'tenant',(SELECT to_jsonb(t) FROM tenants t WHERE t.id=$2))")
        .bind(member.target.organization_id).bind(member.target.tenant_id).fetch_one(&mut **tx).await?)
}
pub(super) struct PreviewBinding<'a> {
    pub token: &'a str,
    pub operation: Uuid,
    pub actor_member: Uuid,
    pub session: Uuid,
    pub identity: i64,
    pub account: i64,
    pub target: Uuid,
    pub kind: &'a str,
    pub digest: &'a str,
    pub version: &'a str,
}
pub(super) async fn preview(
    tx: &mut Transaction<'_, Postgres>,
    p: &PreviewBinding<'_>,
) -> Result<(), AppError> {
    sqlx::query("DELETE FROM permission_change_previews WHERE expires_at<=clock_timestamp()")
        .execute(&mut **tx)
        .await?;
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM permission_change_previews WHERE actor_session_id=$1",
    )
    .bind(p.session)
    .fetch_one(&mut **tx)
    .await?;
    if count >= 128 {
        return Err(AppError::bad_request(
            "当前会话预览数量超限，请等待旧预览过期",
        ));
    }
    sqlx::query("INSERT INTO permission_change_previews(token_hash,operation_id,actor_membership_id,actor_session_id,actor_identity_version,actor_account_version,target_membership_id,kind,request_digest,version,expires_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,clock_timestamp()+interval '3 minutes')")
        .bind(p.token).bind(p.operation).bind(p.actor_member).bind(p.session).bind(p.identity).bind(p.account).bind(p.target).bind(p.kind).bind(p.digest).bind(p.version).execute(&mut **tx).await?;
    Ok(())
}
pub(super) async fn check_preview(
    tx: &mut Transaction<'_, Postgres>,
    p: &PreviewBinding<'_>,
) -> Result<(), AppError> {
    let valid:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM permission_change_previews WHERE token_hash=$1 AND operation_id=$2 AND actor_membership_id=$3 AND actor_session_id=$4 AND actor_identity_version=$5 AND actor_account_version=$6 AND target_membership_id=$7 AND kind=$8 AND request_digest=$9 AND version=$10 AND expires_at>clock_timestamp())")
        .bind(p.token).bind(p.operation).bind(p.actor_member).bind(p.session).bind(p.identity).bind(p.account).bind(p.target).bind(p.kind).bind(p.digest).bind(p.version).fetch_one(&mut **tx).await?;
    if !valid {
        return Err(AppError::conflict(
            "预览已过期或配置、身份、边界与预览不一致",
        ));
    }
    Ok(())
}
pub(super) type Operation = (Uuid, Uuid, Uuid, String, String, Value);
pub(super) async fn operation(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
) -> Result<Option<Operation>, AppError> {
    Ok(sqlx::query_as("SELECT actor_membership_id,actor_session_id,target_membership_id,kind,request_digest,result FROM permission_change_operations WHERE id=$1").bind(id).fetch_optional(&mut **tx).await?)
}
pub(super) async fn save_operation(
    tx: &mut Transaction<'_, Postgres>,
    p: &PreviewBinding<'_>,
    result: &Value,
) -> Result<(), AppError> {
    sqlx::query("INSERT INTO permission_change_operations(id,actor_membership_id,actor_session_id,target_membership_id,kind,request_digest,result) VALUES($1,$2,$3,$4,$5,$6,$7)")
        .bind(p.operation).bind(p.actor_member).bind(p.session).bind(p.target).bind(p.kind).bind(p.digest).bind(result).execute(&mut **tx).await?;
    Ok(())
}
pub(super) async fn capacity(tx: &mut Transaction<'_, Postgres>, id: Uuid) -> Result<(), AppError> {
    sqlx::query("SELECT check_member_relation_capacity($1,clock_timestamp())")
        .bind(id)
        .execute(&mut **tx)
        .await
        .map_err(super::database_error)?;
    Ok(())
}
pub(super) fn version(
    snapshot: &Snapshot,
    catalog: &Value,
    authority: &Value,
    now: DateTime<Utc>,
) -> String {
    let d: Vec<_> = snapshot
        .departments
        .iter()
        .map(|r| {
            (
                r.id,
                r.valid_from <= now,
                r.valid_until.is_some_and(|t| t <= now),
            )
        })
        .collect();
    let p: Vec<_> = snapshot
        .positions
        .iter()
        .map(|r| {
            (
                r.id,
                r.valid_from <= now,
                r.valid_until.is_some_and(|t| t <= now),
            )
        })
        .collect();
    let r: Vec<_> = snapshot
        .roles
        .iter()
        .map(|r| {
            (
                r.id,
                r.valid_from <= now,
                r.valid_until.is_some_and(|t| t <= now),
            )
        })
        .collect();
    crate::util::hash::sha256_hex(&json!({"schema":3,"snapshot":snapshot,"catalog":catalog,"authority":authority,"time":[d,p,r]}).to_string())
}
pub(super) async fn audit_id(
    tx: &mut Transaction<'_, Postgres>,
    actor: Uuid,
    detail: &str,
) -> Result<i64, AppError> {
    Ok(sqlx::query_scalar("SELECT id FROM audit_logs WHERE user_id=$1 AND action='MEMBERSHIP_RELATION_CHANGE' AND detail=$2 ORDER BY id DESC LIMIT 1").bind(actor).bind(detail).fetch_one(&mut **tx).await?)
}
