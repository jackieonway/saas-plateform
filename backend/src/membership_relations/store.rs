use sqlx::{Postgres, Transaction};

use super::{Department, LockedMember, PositionAssignment, Role, Snapshot, StoreError, Target};

pub(super) async fn lock(
    tx: &mut Transaction<'_, Postgres>,
    target: Target,
    identity: i64,
    revision: i64,
) -> Result<LockedMember, StoreError> {
    let row: Option<(i64, i64, String, String)> = sqlx::query_as(
        "SELECT m.identity_version,m.relationship_version,m.member_type,m.status \
         FROM memberships m JOIN organizations o ON o.id=m.organization_id \
         WHERE m.id=$1 AND m.organization_id=$2 AND o.tenant_id=$3 FOR NO KEY UPDATE OF m",
    )
    .bind(target.membership_id)
    .bind(target.organization_id)
    .bind(target.tenant_id)
    .fetch_optional(&mut **tx)
    .await?;
    match row {
        Some((current_identity, current_revision, kind, status))
            if kind == "EMPLOYEE" && status == "ENABLED" =>
        {
            if identity < 1
                || revision < 1
                || current_identity != identity
                || current_revision != revision
            {
                return Err(StoreError::Conflict);
            }
            Ok(LockedMember {
                target,
                identity_version: identity,
                relationship_version: revision,
            })
        }
        _ => Err(StoreError::NotFound),
    }
}

async fn recheck(
    tx: &mut Transaction<'_, Postgres>,
    member: &LockedMember,
) -> Result<i64, StoreError> {
    // A LockedMember cannot be used with another transaction to bypass locking.
    let row: Option<(i64, i64, String, String)> = sqlx::query_as(
        "SELECT m.identity_version,m.relationship_version,m.member_type,m.status \
         FROM memberships m JOIN organizations o ON o.id=m.organization_id \
         WHERE m.id=$1 AND m.organization_id=$2 AND o.tenant_id=$3 FOR NO KEY UPDATE OF m",
    )
    .bind(member.target.membership_id)
    .bind(member.target.organization_id)
    .bind(member.target.tenant_id)
    .fetch_optional(&mut **tx)
    .await?;
    match row {
        Some((identity, version, kind, status))
            if identity == member.identity_version
                && version == member.relationship_version
                && kind == "EMPLOYEE"
                && status == "ENABLED" =>
        {
            Ok(version)
        }
        _ => Err(StoreError::Conflict),
    }
}

pub(super) async fn snapshot(
    tx: &mut Transaction<'_, Postgres>,
    member: &LockedMember,
) -> Result<Snapshot, StoreError> {
    let version = recheck(tx, member).await?;
    let departments = sqlx::query_as(
        "SELECT id,department_id,is_primary,status,valid_from,valid_until FROM membership_departments \
         WHERE membership_id=$1 AND organization_id=$2 ORDER BY id",
    )
    .bind(member.target.membership_id)
    .bind(member.target.organization_id)
    .fetch_all(&mut **tx)
    .await?;
    let positions = sqlx::query_as(
        "SELECT id,position_id,department_id,status,valid_from,valid_until FROM membership_position_assignments \
         WHERE membership_id=$1 AND organization_id=$2 ORDER BY id",
    )
    .bind(member.target.membership_id)
    .bind(member.target.organization_id)
    .fetch_all(&mut **tx)
    .await?;
    let roles = sqlx::query_as(
        "SELECT id,role_id,status,valid_from,valid_until FROM membership_roles \
         WHERE membership_id=$1 AND organization_id=$2 ORDER BY id",
    )
    .bind(member.target.membership_id)
    .bind(member.target.organization_id)
    .fetch_all(&mut **tx)
    .await?;
    Ok(Snapshot {
        version,
        departments,
        positions,
        roles,
    })
}

fn written(member: &mut LockedMember, affected: u64) -> Result<(), StoreError> {
    if affected == 1 {
        member.relationship_version = member
            .relationship_version
            .checked_add(1)
            .ok_or(StoreError::Conflict)?;
        Ok(())
    } else {
        Err(StoreError::Conflict)
    }
}

pub(super) async fn save_department(
    tx: &mut Transaction<'_, Postgres>,
    member: &mut LockedMember,
    relation: &Department,
) -> Result<(), StoreError> {
    recheck(tx, member).await?;
    let affected = sqlx::query(
        "INSERT INTO membership_departments(id,membership_id,organization_id,department_id,is_primary,status,valid_from,valid_until) \
         VALUES($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT(id) DO UPDATE SET \
         is_primary=EXCLUDED.is_primary,status=EXCLUDED.status,valid_from=EXCLUDED.valid_from,valid_until=EXCLUDED.valid_until \
         WHERE membership_departments.membership_id=EXCLUDED.membership_id \
         AND membership_departments.organization_id=EXCLUDED.organization_id \
         AND membership_departments.department_id=EXCLUDED.department_id",
    )
    .bind(relation.id)
    .bind(member.target.membership_id)
    .bind(member.target.organization_id)
    .bind(relation.department_id)
    .bind(relation.is_primary)
    .bind(&relation.status)
    .bind(relation.valid_from)
    .bind(relation.valid_until)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    written(member, affected)
}

pub(super) async fn save_position(
    tx: &mut Transaction<'_, Postgres>,
    member: &mut LockedMember,
    relation: &PositionAssignment,
) -> Result<(), StoreError> {
    recheck(tx, member).await?;
    let affected = sqlx::query(
        "INSERT INTO membership_position_assignments(id,membership_id,organization_id,position_id,department_id,status,valid_from,valid_until) \
         VALUES($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT(id) DO UPDATE SET \
         status=EXCLUDED.status,valid_from=EXCLUDED.valid_from,valid_until=EXCLUDED.valid_until \
         WHERE membership_position_assignments.membership_id=EXCLUDED.membership_id \
         AND membership_position_assignments.organization_id=EXCLUDED.organization_id \
         AND membership_position_assignments.position_id=EXCLUDED.position_id \
         AND membership_position_assignments.department_id IS NOT DISTINCT FROM EXCLUDED.department_id",
    )
    .bind(relation.id)
    .bind(member.target.membership_id)
    .bind(member.target.organization_id)
    .bind(relation.position_id)
    .bind(relation.department_id)
    .bind(&relation.status)
    .bind(relation.valid_from)
    .bind(relation.valid_until)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    written(member, affected)
}

pub(super) async fn save_role(
    tx: &mut Transaction<'_, Postgres>,
    member: &mut LockedMember,
    relation: &Role,
) -> Result<(), StoreError> {
    recheck(tx, member).await?;
    let affected = sqlx::query(
        "INSERT INTO membership_roles(id,membership_id,organization_id,tenant_id,role_id,status,valid_from,valid_until) \
         VALUES($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT(id) DO UPDATE SET \
         status=EXCLUDED.status,valid_from=EXCLUDED.valid_from,valid_until=EXCLUDED.valid_until \
         WHERE membership_roles.membership_id=EXCLUDED.membership_id \
         AND membership_roles.organization_id=EXCLUDED.organization_id \
         AND membership_roles.tenant_id=EXCLUDED.tenant_id AND membership_roles.role_id=EXCLUDED.role_id",
    )
    .bind(relation.id)
    .bind(member.target.membership_id)
    .bind(member.target.organization_id)
    .bind(member.target.tenant_id)
    .bind(relation.role_id)
    .bind(&relation.status)
    .bind(relation.valid_from)
    .bind(relation.valid_until)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    written(member, affected)
}
