use super::{store, Kind};
use crate::{
    authorization::{self, FreshEmployee},
    error::AppError,
    extractors::CurrentUser,
    state::AppState,
};
use serde_json::{json, Value};
use sqlx::{Postgres, Transaction};

pub(super) fn gate(state: &AppState) -> Result<(), AppError> {
    if !state.config.membership_relations_enabled {
        return Err(AppError::forbidden("成员关联候选接口尚未开放"));
    }
    Ok(())
}
pub(super) async fn check(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
    target: &store::Member,
    kind: Kind,
    writing: bool,
    visibility: store::TargetVisibility<'_>,
) -> Result<(FreshEmployee, Value), AppError> {
    gate(state)?;
    // 这里只判断“目标是否仍是同一个成员”用于并发冲突检测，不决定可见性；
    // 可见性谓词与管理范围已在调用方内嵌进首查，故不重复叠加谓词，
    // 也不会把结果返回给用户。
    let fresh_target = store::locate(
        tx,
        target.target.membership_id,
        store::TargetVisibility {
            filter: "true",
            scope: None,
        },
    )
    .await?;
    if fresh_target.target != target.target || fresh_target.identity != target.identity {
        return Err(AppError::conflict("目标成员身份已变化"));
    }
    let proof = authorization::require_employee_context_in_tx(tx, actor).await?;
    let mut rows = authorization::context_menu_rows_in_tx(tx, actor, None).await?;
    rows.sort_by_key(|r| r["id"].as_str().unwrap_or_default().to_owned());
    let permissions = authorization::permissions_of(&rows);
    let mut required = match kind {
        Kind::Departments => vec!["system:user", "system:user:write"],
        Kind::Positions => vec!["system:user", "system:position:assign"],
        Kind::Roles => vec!["system:role:assign"],
    };
    if kind == Kind::Positions && writing {
        required.push("system:user:write");
    }
    if required.iter().any(|p| !permissions.contains(*p)) {
        return Err(AppError::forbidden("缺少当前成员关联操作权限"));
    }
    // 目标组织是否落在管理范围内由首查的 `$2` 参数判定（越界即 404）；
    // 这里只确认操作者自身的范围在事务内没有被改动，防止“读后扩权”。
    crate::routes::require_scope_unchanged_in_tx(
        tx,
        actor,
        visibility.scope.map(|ids| ids.as_slice()),
    )
    .await?;
    let fingerprint = json!({"proof":proof,"targetIdentity":target.identity,"actorUserId":actor.user_id,"sessionId":actor.session_id,"tenantId":actor.tenant_id,"organizationId":actor.org_id,"scope":visibility.scope,"menus":rows});
    Ok((proof, fingerprint))
}

pub(super) async fn delegation(
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
    target: &store::Member,
    before: &saas_platform_backend::membership_relations::Snapshot,
    plan: &saas_platform_backend::membership_relations::plan::Plan,
    kind: Kind,
) -> Result<(), AppError> {
    let expanded =
        saas_platform_backend::membership_relations::plan::expanded_roles(before, &plan.after);
    if kind == Kind::Roles {
        crate::membership_lifecycle::access::require_role_assignment_in_tx(
            tx,
            actor,
            target.user_id,
            &expanded,
        )
        .await?;
    }
    if !plan.affected_assignments.is_empty() {
        crate::membership_lifecycle::access::require_in_tx(tx, actor, "system:position:assign")
            .await?;
    }
    if actor.user_id == target.user_id && kind != Kind::Roles {
        let expansion = match kind {
            Kind::Departments => {
                !saas_platform_backend::membership_relations::plan::expanded_departments(
                    before,
                    &plan.after,
                )
                .is_empty()
            }
            Kind::Positions => {
                !saas_platform_backend::membership_relations::plan::expanded_positions(
                    before,
                    &plan.after,
                )
                .is_empty()
            }
            Kind::Roles => false,
        };
        if expansion {
            let proof = crate::authorization::require_employee_context_in_tx(tx, actor).await?;
            if !proof.is_super_admin
                || !crate::membership_lifecycle::access::is_actual_platform_root_in_tx(tx, actor)
                    .await?
            {
                return Err(AppError::forbidden("不能自行新增或扩展本人的关联授权来源"));
            }
        }
    }
    Ok(())
}
