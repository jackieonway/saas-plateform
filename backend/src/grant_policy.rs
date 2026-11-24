//! Authorization ceilings and delegation rules shared by editors and runtime reads.
use std::collections::HashSet;

use serde_json::{json, Value};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::{authorization, error::AppError, extractors::CurrentUser};

const PLATFORM_PERMISSIONS: &[&str] = &[
    "system:tenant",
    "system:oauth",
    "system:settings",
    "system:application",
    "system:menu",
    "system:session",
    "system:interface:write",
    "system:interface:verify",
    "system:region",
    "system:data-grant:write",
    "system:data-policy:write",
    "system:data-policy:publish",
    "system:position:data-policy",
    "system:member-customization:write",
    "system:deployment:read",
    "system:deployment:write",
    "system:distribution:read",
    "system:distribution:write",
    "system:account:write",
    "system:account:reset-password",
];

pub(crate) fn permission_allowed(kind: &str, platform_root: bool, permission: &str) -> bool {
    (platform_root
        || !PLATFORM_PERMISSIONS.iter().any(|base| {
            permission == *base
                || permission
                    .strip_prefix(base)
                    .is_some_and(|rest| rest.starts_with(':'))
        }))
        && (kind != "STORE"
            || !matches!(permission, "system:organization" | "system:authorization"))
}

/// Only trusted, source-defined SQL expressions may be passed to this helper.
pub(crate) fn menu_guard(org_expression: &str, menu_expression: &str) -> String {
    let capability = menu_capability_guard(org_expression, menu_expression);
    format!("{capability} AND NOT EXISTS (WITH RECURSIVE gp_chain AS ( \
          SELECT id,parent_id,tenant_id FROM organizations WHERE id={org_expression} \
          UNION SELECT o.id,o.parent_id,o.tenant_id FROM organizations o JOIN gp_chain c ON o.id=c.parent_id AND o.tenant_id=c.tenant_id \
        ) SELECT 1 FROM gp_chain c JOIN menus gp_menu ON gp_menu.id={menu_expression} \
          WHERE NOT EXISTS(SELECT 1 FROM organization_menus om WHERE om.organization_id=c.id AND om.menu_id=gp_menu.id) \
          OR NOT EXISTS(SELECT 1 FROM organization_applications oa WHERE oa.organization_id=c.id AND oa.application_id=gp_menu.application_id))")
}

pub(crate) fn menu_capability_guard(org_expression: &str, menu_expression: &str) -> String {
    let platform = PLATFORM_PERMISSIONS
        .iter()
        .map(|p| format!("'{p}'"))
        .collect::<Vec<_>>()
        .join(",");
    let platform_children = PLATFORM_PERMISSIONS
        .iter()
        .map(|p| format!("'{p}:%'"))
        .collect::<Vec<_>>()
        .join(",");
    format!("EXISTS (SELECT 1 FROM organizations gp_o JOIN tenants gp_t ON gp_t.id=gp_o.tenant_id \
        JOIN menus gp_m ON gp_m.id={menu_expression} WHERE gp_o.id={org_expression} \
        AND ((gp_t.is_platform AND gp_o.parent_id IS NULL) OR (COALESCE(gp_m.permission,'') NOT IN ({platform}) AND NOT (COALESCE(gp_m.permission,'') LIKE ANY(ARRAY[{platform_children}])))) \
        AND (gp_o.organization_type<>'STORE' OR COALESCE(gp_m.permission,'') NOT IN ('system:organization','system:authorization')))")
}

async fn is_platform_actor(
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
) -> Result<bool, AppError> {
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM organizations o JOIN tenants t ON t.id=o.tenant_id WHERE o.id=$1 AND o.tenant_id=$2 AND o.parent_id IS NULL AND t.is_platform)")
        .bind(actor.org_id).bind(actor.tenant_id).fetch_one(&mut **tx).await?)
}

/// Serialize delegation with changes to the same tenant's grant hierarchy.
pub(crate) async fn lock_tenant_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    tenant: Uuid,
) -> Result<(), AppError> {
    sqlx::query("SELECT id FROM tenants WHERE id=$1 FOR NO KEY UPDATE")
        .bind(tenant)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

pub(crate) async fn require_organization_manager_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
    org: Uuid,
) -> Result<(), AppError> {
    let rows = authorization::context_menu_rows_in_tx(tx, actor, None).await?;
    if !authorization::permissions_of(&rows).contains("system:authorization") {
        return Err(AppError::forbidden("无组织授权管理权限"));
    }
    if !is_platform_actor(tx, actor).await? && org == actor.org_id {
        return Err(AppError::forbidden("本组织权限上限由上级管理员维护"));
    }
    Ok(())
}

/// Only the fresh platform-root super administrator can initially delegate a
/// newly registered catalog entry. This exception does not grant runtime access.
pub(crate) async fn delegable_menu_ids_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
) -> Result<HashSet<Uuid>, AppError> {
    let proof = authorization::require_employee_context_in_tx(tx, actor).await?;
    if proof.is_super_admin && is_platform_actor(tx, actor).await? {
        let ids: Vec<Uuid> = sqlx::query_scalar("SELECT m.id FROM menus m JOIN applications a ON a.id=m.application_id WHERE m.status='ENABLED' AND a.status='ENABLED'")
            .fetch_all(&mut **tx).await?;
        if authorization::require_employee_context_in_tx(tx, actor).await? != proof {
            return Err(AppError::unauthorized("管理员身份已在授权读取期间变更"));
        }
        return Ok(ids.into_iter().collect());
    }
    let rows = authorization::context_menu_rows_in_tx(tx, actor, None).await?;
    Ok(rows
        .iter()
        .filter_map(|m| m["id"].as_str()?.parse().ok())
        .collect())
}

pub(crate) async fn ensure_menus_delegable_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
    menu_ids: &[Uuid],
) -> Result<(), AppError> {
    let allowed = delegable_menu_ids_in_tx(tx, actor).await?;
    if menu_ids.iter().any(|id| !allowed.contains(id)) {
        return Err(AppError::forbidden("不能授予超出本人可委派范围的菜单"));
    }
    Ok(())
}

/// Application switches are grants in their own right, even when the request
/// contains no menu entries. Use the same catalog exception as menu delegation.
pub(crate) async fn delegable_application_ids_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
) -> Result<HashSet<Uuid>, AppError> {
    let proof = authorization::require_employee_context_in_tx(tx, actor).await?;
    let catalog = proof.is_super_admin && is_platform_actor(tx, actor).await?;
    let menus: Vec<Uuid> = if catalog {
        Vec::new()
    } else {
        delegable_menu_ids_in_tx(tx, actor)
            .await?
            .into_iter()
            .collect()
    };
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT a.id FROM applications a WHERE a.status='ENABLED' AND ($1 OR EXISTS( \
         SELECT 1 FROM menus m WHERE m.application_id=a.id AND m.id=ANY($2)))",
    )
    .bind(catalog)
    .bind(&menus)
    .fetch_all(&mut **tx)
    .await?;
    if authorization::require_employee_context_in_tx(tx, actor).await? != proof {
        return Err(AppError::unauthorized("管理员身份已在授权读取期间变更"));
    }
    Ok(ids.into_iter().collect())
}

pub(crate) async fn ensure_applications_delegable_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
    applications: &[Uuid],
) -> Result<(), AppError> {
    let allowed = delegable_application_ids_in_tx(tx, actor).await?;
    if applications.iter().any(|id| !allowed.contains(id)) {
        return Err(AppError::forbidden(
            "不能授予已停用或超出本人可委派范围的应用",
        ));
    }
    Ok(())
}

pub(crate) async fn ensure_roles_delegable_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
    roles: &[Uuid],
) -> Result<(), AppError> {
    let menus: Vec<Uuid> =
        sqlx::query_scalar("SELECT DISTINCT menu_id FROM role_menus WHERE role_id=ANY($1)")
            .bind(roles)
            .fetch_all(&mut **tx)
            .await?;
    ensure_menus_delegable_in_tx(tx, actor, &menus).await
}

/// The same response is used for organization editors and role menu pickers.
/// Role pickers expose actual grants; organization editors expose lawful new grants.
pub(crate) async fn organization_options_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
    org: Uuid,
    effective_only: bool,
) -> Result<Value, AppError> {
    let (tenant, parent, kind, platform): (Uuid, Option<Uuid>, String, bool) = sqlx::query_as(
        "SELECT o.tenant_id,o.parent_id,o.organization_type,t.is_platform FROM organizations o JOIN tenants t ON t.id=o.tenant_id WHERE o.id=$1")
        .bind(org).fetch_optional(&mut **tx).await?.ok_or_else(|| AppError::not_found("组织不存在"))?;
    let platform_actor = is_platform_actor(tx, actor).await?;
    let can_manage = effective_only || platform_actor || org != actor.org_id;
    let effective_only = effective_only || !can_manage;
    let delegated = delegable_menu_ids_in_tx(tx, actor).await?;
    let mut upper = String::new();
    if effective_only {
        upper = format!(" AND {}", menu_guard("$1", "m.id"));
    } else if parent.is_some() {
        upper = format!(" AND {}", menu_guard("$3", "m.id"));
    }
    let sql = format!("SELECT jsonb_build_object('id',m.id,'parentId',m.parent_id,'type',m.type,'title',m.title, \
        'path',COALESCE(m.path,''),'icon',COALESCE(m.icon,''),'permission',COALESCE(m.permission,''), \
        'linkUrl',m.link_url,'linkTarget',m.link_target,'sortOrder',m.sort_order,'visible',m.visible, \
        'applicationId',m.application_id,'authorized',EXISTS(SELECT 1 FROM organization_menus om \
          JOIN organization_applications oa ON oa.organization_id=om.organization_id AND oa.application_id=m.application_id \
          WHERE om.organization_id=$1 AND om.menu_id=m.id)) \
        FROM menus m JOIN applications a ON a.id=m.application_id AND a.status='ENABLED' \
        JOIN tenant_menus tm ON tm.menu_id=m.id AND tm.tenant_id=$2 \
        JOIN tenant_applications ta ON ta.application_id=a.id AND ta.tenant_id=$2 \
        WHERE m.status='ENABLED' AND ($3::uuid IS NULL OR $3::uuid IS NOT NULL) {upper} ORDER BY m.sort_order,m.created_at");
    let mut rows: Vec<Value> = sqlx::query_scalar(&sql)
        .bind(org)
        .bind(tenant)
        .bind(parent)
        .fetch_all(&mut **tx)
        .await?;
    rows.retain(|m| {
        let id = m["id"].as_str().and_then(|id| id.parse::<Uuid>().ok());
        permission_allowed(
            &kind,
            platform && parent.is_none(),
            m["permission"].as_str().unwrap_or_default(),
        ) && id.is_some_and(|id| delegated.contains(&id))
    });
    prune_empty_directories(&mut rows);
    let app_ids: HashSet<Uuid> = rows
        .iter()
        .filter_map(|m| m["applicationId"].as_str()?.parse().ok())
        .collect();
    let apps: Vec<Value> = sqlx::query_scalar("SELECT jsonb_build_object('id',a.id,'code',a.code,'name',a.name,'icon',COALESCE(a.icon,''), \
        'authorized',EXISTS(SELECT 1 FROM organization_applications oa WHERE oa.organization_id=$1 AND oa.application_id=a.id)) \
        FROM applications a WHERE a.id=ANY($2) ORDER BY a.sort_order,a.created_at")
        .bind(org).bind(app_ids.into_iter().collect::<Vec<_>>()).fetch_all(&mut **tx).await?;
    Ok(options_response(apps, rows, can_manage))
}

fn prune_empty_directories(rows: &mut Vec<Value>) {
    loop {
        let parents: HashSet<String> = rows
            .iter()
            .filter_map(|m| m["parentId"].as_str().map(str::to_owned))
            .collect();
        let previous = rows.len();
        rows.retain(|m| {
            m["type"] != "DIR" || m["id"].as_str().is_some_and(|id| parents.contains(id))
        });
        if previous == rows.len() {
            break;
        }
    }
}

fn options_response(mut apps: Vec<Value>, rows: Vec<Value>, can_manage: bool) -> Value {
    let mut menus = serde_json::Map::new();
    for app in &mut apps {
        let items: Vec<Value> = rows
            .iter()
            .filter(|m| m["applicationId"] == app["id"])
            .cloned()
            .collect();
        app["menuCount"] = json!(items.len());
        app["authorizedMenuCount"] =
            json!(items.iter().filter(|m| m["authorized"] == true).count());
        if let Some(id) = app["id"].as_str() {
            menus.insert(id.to_owned(), json!(items));
        }
    }
    json!({"applications":apps,"menus":menus,"canManage":can_manage,
        "readOnlyReason":if can_manage { "" } else { "本组织权限上限由上级管理员维护" }})
}

pub(crate) fn filter_tenant_options(
    mut options: Value,
    platform: bool,
    delegated: &HashSet<Uuid>,
    delegated_applications: &HashSet<Uuid>,
) -> Value {
    if let Some(groups) = options["menus"].as_object_mut() {
        for rows in groups.values_mut().filter_map(Value::as_array_mut) {
            rows.retain(|m| {
                permission_allowed(
                    "COMPANY",
                    platform,
                    m["permission"].as_str().unwrap_or_default(),
                ) && m["id"]
                    .as_str()
                    .and_then(|id| id.parse().ok())
                    .is_some_and(|id| delegated.contains(&id))
            });
            prune_empty_directories(rows);
        }
    }
    let menus = options["menus"].clone();
    if let Some(apps) = options["applications"].as_array_mut() {
        apps.retain(|app| {
            app["id"]
                .as_str()
                .and_then(|id| id.parse().ok())
                .is_some_and(|id| delegated_applications.contains(&id))
        });
        for app in apps {
            let rows = app["id"].as_str().and_then(|id| menus[id].as_array());
            app["menuCount"] = json!(rows.map_or(0, Vec::len));
            app["authorizedMenuCount"] = json!(rows.map_or(0, |rows| rows
                .iter()
                .filter(|m| m["authorized"] == true)
                .count()));
        }
    }
    if let Some(groups) = options["menus"].as_object_mut() {
        groups.retain(|id, _| {
            id.parse()
                .ok()
                .is_some_and(|id| delegated_applications.contains(&id))
        });
    }
    options["canManage"] = json!(true);
    options["readOnlyReason"] = json!("");
    options
}

pub(crate) async fn validate_tenant_grants_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
    tenant: Uuid,
    menus: &[Uuid],
) -> Result<(), AppError> {
    if !is_platform_actor(tx, actor).await?
        || !authorization::permissions_of(
            &authorization::context_menu_rows_in_tx(tx, actor, None).await?,
        )
        .contains("system:tenant")
    {
        return Err(AppError::forbidden(
            "仅具备租户管理权限的平台根组织可调整租户授权",
        ));
    }
    let platform: bool = sqlx::query_scalar("SELECT is_platform FROM tenants WHERE id=$1")
        .bind(tenant)
        .fetch_one(&mut **tx)
        .await?;
    let permissions: Vec<String> =
        sqlx::query_scalar("SELECT COALESCE(permission,'') FROM menus WHERE id=ANY($1)")
            .bind(menus)
            .fetch_all(&mut **tx)
            .await?;
    if permissions
        .iter()
        .any(|p| !permission_allowed("COMPANY", platform, p))
    {
        return Err(AppError::bad_request("普通租户不能获授平台专属管理能力"));
    }
    ensure_menus_delegable_in_tx(tx, actor, menus).await
}

pub(crate) async fn validate_organization_grants_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
    org: Uuid,
    applications: &[Uuid],
    menus: &[Uuid],
) -> Result<(), AppError> {
    require_organization_manager_in_tx(tx, actor, org).await?;
    let options = organization_options_in_tx(tx, actor, org, false).await?;
    let app_set: HashSet<Uuid> = options["applications"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| a["id"].as_str()?.parse().ok())
        .collect();
    let menu_set: HashSet<Uuid> = options["menus"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.values())
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(|m| m["id"].as_str()?.parse().ok())
        .collect();
    if applications.iter().any(|id| !app_set.contains(id))
        || menus.iter().any(|id| !menu_set.contains(id))
    {
        return Err(AppError::forbidden(
            "授权超出上级、目标组织类型或本人可委派范围",
        ));
    }
    Ok(())
}

/// Removing a grant also removes descendants' stored grants, so re-enabling a
/// parent cannot silently resurrect a previously withdrawn child permission.
pub(crate) async fn reconcile_tenant_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    tenant: Uuid,
) -> Result<(), AppError> {
    let guard = menu_guard("om.organization_id", "om.menu_id");
    sqlx::query(&format!("DELETE FROM organization_menus om USING organizations o WHERE o.id=om.organization_id AND o.tenant_id=$1 AND (NOT ({guard}) \
        OR NOT EXISTS(SELECT 1 FROM tenant_menus tm WHERE tm.tenant_id=$1 AND tm.menu_id=om.menu_id))"))
        .bind(tenant).execute(&mut **tx).await?;
    sqlx::query("DELETE FROM organization_applications oa USING organizations selected WHERE selected.id=oa.organization_id AND selected.tenant_id=$1 \
        AND (NOT EXISTS(SELECT 1 FROM tenant_applications ta WHERE ta.tenant_id=$1 AND ta.application_id=oa.application_id) \
        OR EXISTS(WITH RECURSIVE chain AS (SELECT id,parent_id,tenant_id FROM organizations WHERE id=selected.id \
          UNION SELECT o.id,o.parent_id,o.tenant_id FROM organizations o JOIN chain c ON o.id=c.parent_id AND o.tenant_id=c.tenant_id) \
          SELECT 1 FROM chain c WHERE NOT EXISTS(SELECT 1 FROM organization_applications parent_grant WHERE parent_grant.organization_id=c.id AND parent_grant.application_id=oa.application_id)))")
        .bind(tenant).execute(&mut **tx).await?;
    sqlx::query("DELETE FROM role_menus rm USING roles r WHERE r.id=rm.role_id AND r.tenant_id=$1 AND NOT EXISTS(SELECT 1 FROM organization_menus om WHERE om.organization_id=r.organization_id AND om.menu_id=rm.menu_id)")
        .bind(tenant).execute(&mut **tx).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_capabilities_never_include_platform_or_organization_control() {
        for permission in PLATFORM_PERMISSIONS
            .iter()
            .copied()
            .chain(["system:organization", "system:authorization"])
        {
            assert!(
                !permission_allowed("STORE", false, permission),
                "{permission}"
            );
        }
        assert!(permission_allowed("STORE", false, "stores:daily-report"));
        assert!(permission_allowed("STORE", false, "system:role"));
        assert!(permission_allowed("COMPANY", true, "system:tenant"));
        assert!(!permission_allowed("COMPANY", false, "system:tenant"));
    }

    #[test]
    fn empty_directory_branches_are_removed_without_hiding_usable_siblings() {
        let mut rows = vec![
            json!({"id":"root","type":"DIR"}),
            json!({"id":"empty","parentId":"root","type":"DIR"}),
            json!({"id":"menu","parentId":"root","type":"MENU"}),
        ];
        prune_empty_directories(&mut rows);
        assert_eq!(
            rows.iter()
                .map(|m| m["id"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["root", "menu"]
        );
        rows.retain(|m| m["id"] != "menu");
        prune_empty_directories(&mut rows);
        assert!(rows.is_empty());
    }
}
