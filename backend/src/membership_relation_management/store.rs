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
/// 目标成员定位 SQL。两个约束都是必填片段而不是可选开关：
/// `visibility` 是成员可见性谓词，`$2` 是当前身份的管理组织范围（平台根为 NULL）。
/// 与成员列表 `list` 的 `... AND ($n::uuid[] IS NULL OR m.organization_id=ANY($n))`
/// 完全同构，越界不再依赖 Rust 侧二次判断。
pub(super) fn locate_sql(visibility: &str) -> String {
    format!(
        "SELECT m.user_id,m.organization_id,o.tenant_id,m.identity_version,m.relationship_version \
         FROM memberships m JOIN users u ON u.id=m.user_id JOIN organizations o ON o.id=m.organization_id \
         JOIN tenants t ON t.id=o.tenant_id \
         WHERE m.id=$1 AND ({visibility}) \
         AND ($2::uuid[] IS NULL OR m.organization_id=ANY($2)) \
         AND m.member_type='EMPLOYEE' AND m.status='ENABLED' \
         AND u.status='ENABLED' AND t.status='ENABLED' \
         AND (t.expires_at IS NULL OR t.expires_at>clock_timestamp()) AND org_chain_active(o.id) \
         AND (org_chain_expires_at(o.id) IS NULL OR org_chain_expires_at(o.id)>clock_timestamp())"
    )
}
/// 目标可见性的两个维度，必须成对传递：
/// `filter` 是成员可见性谓词（SQL 别名固定 m / o），`scope` 是管理组织范围。
/// 打包成一个参数，避免出现“只传谓词、忘传范围”的半套调用。
#[derive(Clone, Copy)]
pub(super) struct TargetVisibility<'a> {
    pub filter: &'a str,
    pub scope: Option<&'a Vec<Uuid>>,
}
/// 写事务提交前的“仍可见”复核 SQL，与 [`locate_sql`] 共用同一组约束片段；
/// 单独抽出来是为了让测试能锁定两者口径一致，避免只改定位、忘改复核。
pub(super) fn visible_sql(visibility: &str) -> String {
    format!(
        "SELECT EXISTS(SELECT 1 FROM memberships m JOIN organizations o ON o.id=m.organization_id \
         WHERE m.id=$1 AND ({visibility}) \
         AND ($2::uuid[] IS NULL OR m.organization_id=ANY($2)))"
    )
}
/// 目标成员定位，两个约束都内嵌在 SELECT 中而不是先查一次 EXISTS，
/// 与成员列表、成员详情两个主查询保持同一语义：越界目标与不存在目标
/// 都在同一次查询里返回 404，不会出现“先判定可见、再读出已被范围排除的行”的窗口。
pub(super) async fn locate(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    visibility: TargetVisibility<'_>,
) -> Result<Member, AppError> {
    let sql = locate_sql(visibility.filter);
    let row: Option<(Uuid, Uuid, Uuid, i64, i64)> = sqlx::query_as(&sql)
        .bind(id)
        .bind(visibility.scope)
        .fetch_optional(&mut **tx)
        .await?;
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

#[cfg(test)]
mod tests {
    use super::{locate_sql, visible_sql};

    #[test]
    fn locate_always_embeds_the_visibility_predicate() {
        let predicate = "(o.tenant_id='0190'::uuid AND m.member_type='EMPLOYEE')";
        let sql = locate_sql(predicate);
        assert!(sql.contains(predicate), "谓词必须原样进入 SQL");
        assert!(sql.contains("m.id=$1"));
        assert!(sql.contains("m.member_type='EMPLOYEE'"));
        // 换成另一个谓词时，旧条件必须消失，证明它不是被追加的固定片段。
        let other = locate_sql("true");
        assert!(other.contains("(true)"));
        assert!(!other.contains("o.tenant_id='0190'::uuid"));
    }

    /// 管理组织范围走 `$2` 绑定，与成员列表的 `($n::uuid[] IS NULL OR ... ANY($n))`
    /// 同一写法；不能退化成“只在 Rust 侧比较 id”。
    #[test]
    fn locate_always_applies_the_management_organization_scope() {
        let sql = locate_sql("true");
        assert!(sql.contains("$2::uuid[] IS NULL OR m.organization_id=ANY($2)"));
        assert_eq!(
            sql.matches("$2").count(),
            2,
            "范围必须既判空又参与 ANY，缺一不可"
        );
    }

    /// 定位与提交前复核必须用同一组约束；否则会出现“读得到、写前复核却放过越界”。
    #[test]
    fn visibility_recheck_matches_the_locating_constraints() {
        let predicate = "(m.member_type='EMPLOYEE')";
        let scope_clause = "($2::uuid[] IS NULL OR m.organization_id=ANY($2))";
        for sql in [locate_sql(predicate), visible_sql(predicate)] {
            assert!(sql.contains(predicate));
            assert!(sql.contains(scope_clause));
            assert!(sql.contains("m.id=$1"));
        }
    }
}
