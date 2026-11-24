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
    // 显式登记最小功能合同；多入口按钮的菜单父级不能决定其依赖。
    // 两端必须已在同一系统应用中登记；保留已有依赖及逻辑功能身份。
    sqlx::query(
        "INSERT INTO application_permission_dependencies(application_id,permission_id,required_permission_id) \
         SELECT operation.application_id,operation.id,required.id \
         FROM (VALUES \
             ('system:user:write','system:user'), \
             ('system:customer:write','system:customer'), \
             ('system:role:assign','system:role'), \
             ('system:position:assign','system:user'), \
             ('system:position:assign','system:position'), \
             ('system:data-policy:write','system:data-policy:read'), \
             ('system:data-policy:publish','system:data-policy:read'), \
             ('system:position:data-policy','system:data-policy:read'), \
             ('system:member-customization:write','system:member-customization:read') \
         ) AS dependency(operation_code,required_code) \
         JOIN applications app ON app.code='system' \
         JOIN application_permissions operation ON operation.application_id=app.id \
             AND operation.code=dependency.operation_code \
         JOIN application_permissions required ON required.application_id=operation.application_id \
             AND required.code=dependency.required_code \
         ON CONFLICT(permission_id,required_permission_id) DO NOTHING",
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}
