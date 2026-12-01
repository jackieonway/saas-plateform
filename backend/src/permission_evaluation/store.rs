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
    load_on(&mut connection, b, app).await
}

pub(super) async fn load_on(
    connection: &mut PgConnection,
    b: EmployeeBinding,
    app: Uuid,
) -> Result<Snapshot, AppError> {
    // One statement: identity proof, membership sources and ceilings share an MVCC snapshot.
    let value: Option<serde_json::Value> = sqlx::query_scalar(include_str!("snapshot.sql"))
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
