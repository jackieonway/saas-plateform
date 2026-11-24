use super::{EmployeeBinding, Snapshot};
use crate::error::AppError;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

pub(super) async fn load(
    pool: &PgPool,
    b: EmployeeBinding,
    app: Uuid,
) -> Result<Snapshot, AppError> {
    let mut connection = pool.acquire().await.map_err(|_| AppError::Unavailable)?;
    load_on(&mut connection, b, app, false).await
}

pub(super) async fn load_on(
    connection: &mut PgConnection,
    b: EmployeeBinding,
    app: Uuid,
    subject: bool,
) -> Result<Snapshot, AppError> {
    let sql = if subject {
        let original = include_str!("snapshot.sql");
        let tail = original
            .split_once("ancestors AS (")
            .ok_or(AppError::Unavailable)?
            .1;
        format!("WITH RECURSIVE clock AS (SELECT statement_timestamp() AS at), identity AS (\
          SELECT m.id,o.organization_type,(o.parent_id IS NULL AND root.n=1) AS tenant_root,\
           (t.is_platform AND o.parent_id IS NULL AND root.n=1) AS platform_root,\
           LEAST(t.expires_at,org_chain_expires_at(o.id),'9999-12-31T00:00:00Z'::timestamptz) AS deadline \
          FROM memberships m JOIN users u ON u.id=m.user_id JOIN organizations o ON o.id=m.organization_id \
          JOIN tenants t ON t.id=o.tenant_id CROSS JOIN LATERAL \
           (SELECT count(*) n FROM organizations WHERE tenant_id=t.id AND parent_id IS NULL) root \
          WHERE m.id=$4 AND m.user_id=$1 AND t.id=$2 AND o.id=$3 AND m.identity_version=$5 \
           AND u.session_version=$6 AND m.member_type='EMPLOYEE' AND m.status='ENABLED' \
           AND u.status='ENABLED' AND t.status='ENABLED' AND (t.expires_at IS NULL OR t.expires_at>statement_timestamp()) \
           AND org_chain_active(o.id) AND $7::uuid IS NOT NULL), ancestors AS ({tail}")
    } else {
        include_str!("snapshot.sql").to_owned()
    };
    // One statement: identity proof, membership sources and ceilings share an MVCC snapshot.
    let value: Option<serde_json::Value> = sqlx::query_scalar(&sql)
        .bind(b.user)
        .bind(b.tenant)
        .bind(b.organization)
        .bind(b.member)
        .bind(b.identity_version)
        .bind(b.account_version)
        .bind(b.session)
        .bind(app)
        .fetch_optional(connection)
        .await
        .map_err(|_| AppError::Unavailable)?;
    serde_json::from_value(value.ok_or_else(|| AppError::unauthorized("员工授权上下文已失效"))?)
        .map_err(|_| AppError::Unavailable)
}
