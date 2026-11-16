//! Explicit fresh-install candidate catalog. No runtime menu writes or grants.
use anyhow::Result;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

/// Register exact existing menu permissions with independent stable identities.
/// Duplicate menu entrances resolve to one entry. This does not authorize any
/// member or activate the new evaluator. Retired codes are never resurrected.
pub async fn initialize_in_tx(tx: &mut Transaction<'_, Postgres>) -> Result<()> {
    let entries: Vec<(Uuid, String, bool)> = sqlx::query_as(
        "SELECT application_id,permission,bool_or(type='MENU') FROM menus \
         WHERE COALESCE(permission,'')<>'' AND type IN ('MENU','BUTTON') \
         GROUP BY application_id,permission ORDER BY application_id,permission",
    )
    .fetch_all(&mut **tx)
    .await?;
    for (application, code, page) in entries {
        sqlx::query(
            "INSERT INTO application_permissions(id,application_id,code,kind) VALUES($1,$2,$3,$4) \
             ON CONFLICT(application_id,code) DO NOTHING",
        )
        .bind(Uuid::now_v7())
        .bind(application)
        .bind(code)
        .bind(if page { "PAGE" } else { "OPERATION" })
        .execute(&mut **tx)
        .await?;
    }
    // The dependency table is a storage foundation only in this phase. The
    // unified evaluator phase registers the actual operation/page contracts;
    // menu parentage alone cannot decide dependencies for multi-entry actions.
    Ok(())
}
