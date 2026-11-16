//! Candidate member relations, deliberately disconnected from HTTP and runtime authorization.
//! Callers must authorize the exact member and retain their transaction through audit/commit.
mod store;

use chrono::{DateTime, Utc};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

/// Exact organization member target; a user account is never a substitute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    /// Owning tenant, verified through the organization.
    pub tenant_id: Uuid,
    /// Actual member organization.
    pub organization_id: Uuid,
    /// Stable concrete employee member.
    pub membership_id: Uuid,
}

/// An interval is half-open; `None` ends at positive infinity.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Department {
    /// Immutable relation identity.
    pub id: Uuid,
    /// Department in the member's own organization.
    pub department_id: Uuid,
    /// At most one effective primary department at each instant.
    pub is_primary: bool,
    /// ENABLED or DISABLED; database checks remain authoritative.
    pub status: String,
    /// Inclusive start.
    pub valid_from: DateTime<Utc>,
    /// Exclusive end.
    pub valid_until: Option<DateTime<Utc>>,
}

/// A position is bound separately to its own optional assignment department.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct PositionAssignment {
    /// Immutable assignment identity.
    pub id: Uuid,
    /// Stable position directory identity, never a position name.
    pub position_id: Uuid,
    /// `None` means an organization-level assignment, with no department match.
    pub department_id: Option<Uuid>,
    /// ENABLED or DISABLED.
    pub status: String,
    /// Inclusive start.
    pub valid_from: DateTime<Utc>,
    /// Exclusive end.
    pub valid_until: Option<DateTime<Utc>>,
}

/// An explicitly assigned member role; role definitions may belong to valid ancestors.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Role {
    /// Immutable assignment identity.
    pub id: Uuid,
    /// Role definition in the same tenant and member's ancestor chain.
    pub role_id: Uuid,
    /// ENABLED or DISABLED.
    pub status: String,
    /// Inclusive start.
    pub valid_from: DateTime<Utc>,
    /// Exclusive end.
    pub valid_until: Option<DateTime<Utc>>,
}

/// Full persisted relations, including ended history. Not an authorization result.
#[derive(Debug, PartialEq, Eq)]
pub struct Snapshot {
    /// Relationship revision, independent of credential identity generation.
    pub version: i64,
    /// Ordered by immutable relation id.
    pub departments: Vec<Department>,
    /// Ordered by immutable assignment id.
    pub positions: Vec<PositionAssignment>,
    /// Ordered by immutable assignment id.
    pub roles: Vec<Role>,
}

/// Exact locked target and optimistic revisions; each operation reacquires and
/// rechecks the row in its supplied transaction. This is storage qualification,
/// not permission to manage the employee.
pub struct LockedMember {
    target: Target,
    identity_version: i64,
    relationship_version: i64,
}

/// Storage errors preserve SQL causes for the caller's existing error boundary.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// No employee exists in this exact tenant/organization/member context.
    #[error("exact employee member unavailable")]
    NotFound,
    /// Member identity generation or relationship snapshot changed.
    #[error("member relation version conflict")]
    Conflict,
    /// Database constraints, connection or transaction failed.
    #[error("member relationship storage failed")]
    Database(#[from] sqlx::Error),
}

/// Lock the exact enabled employee and compare identity plus relationship revision.
/// The caller must already have checked management permission and must recheck it
/// after lock waits. This function neither commits nor activates new authorization.
pub async fn lock_member(
    tx: &mut Transaction<'_, Postgres>,
    target: Target,
    expected_identity_version: i64,
    expected_relationship_version: i64,
) -> Result<LockedMember, StoreError> {
    store::lock(
        tx,
        target,
        expected_identity_version,
        expected_relationship_version,
    )
    .await
}

impl LockedMember {
    /// Read every stored relation under the held member lock, retaining history.
    pub async fn snapshot(
        &self,
        tx: &mut Transaction<'_, Postgres>,
    ) -> Result<Snapshot, StoreError> {
        store::snapshot(tx, self).await
    }

    /// Insert or replace mutable fields of one department relation; ownership is immutable.
    /// Full-set replacement, capacity, delegation and audit belong to the next phase.
    pub async fn save_department(
        &mut self,
        tx: &mut Transaction<'_, Postgres>,
        relation: &Department,
    ) -> Result<(), StoreError> {
        store::save_department(tx, self, relation).await
    }

    /// Insert or replace one stable position assignment, without merging departments.
    pub async fn save_position(
        &mut self,
        tx: &mut Transaction<'_, Postgres>,
        relation: &PositionAssignment,
    ) -> Result<(), StoreError> {
        store::save_position(tx, self, relation).await
    }

    /// Insert or replace one member role; database validates tenant and ancestor binding.
    pub async fn save_role(
        &mut self,
        tx: &mut Transaction<'_, Postgres>,
        relation: &Role,
    ) -> Result<(), StoreError> {
        store::save_role(tx, self, relation).await
    }
}
