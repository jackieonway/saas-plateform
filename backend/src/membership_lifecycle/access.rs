//! 员工、客户与全局账号管理使用独立能力，读取权限不隐含写入权限。
use std::collections::HashSet;

use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::{authorization, error::AppError, extractors::CurrentUser, identity_policy::MemberType};

/// 原生成员读取共用功能权限求值与只读快照；SQL 别名固定为 m / o。
/// 此处只保留“同租户 + 当前组织子树 + 成员类型功能权限”。
pub(crate) async fn member_read<'a>(
    state: &'a crate::state::AppState,
    actor: &CurrentUser,
    action: &str,
    member_types: Option<&[&str]>,
) -> Result<
    (
        Transaction<'a, Postgres>,
        String,
        crate::permission_evaluation::Evaluation,
    ),
    AppError,
> {
    let mut tx = state.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let proof = crate::permission_evaluation::load_system_in_tx(&mut tx, actor).await?;
    let employee = member_types.is_none_or(|types| types.contains(&"EMPLOYEE"));
    let customer = member_types.is_none_or(|types| types.contains(&"CUSTOMER"));
    let predicate =
        crate::permission_evaluation::member_visibility_sql(&proof, "m", "o", employee, customer)?;
    let _ = action;
    Ok((tx, predicate, proof))
}

/// 详情 URL 同时承载员工和客户，按实际具备功能的业务变体分别求值。
pub(crate) async fn member_detail_read<'a>(
    state: &'a crate::state::AppState,
    actor: &CurrentUser,
) -> Result<
    (
        Transaction<'a, Postgres>,
        String,
        crate::permission_evaluation::Evaluation,
        Vec<&'static str>,
    ),
    AppError,
> {
    let mut tx = state.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let proof = crate::permission_evaluation::load_system_in_tx(&mut tx, actor).await?;
    let mut available = Vec::new();
    if proof.function("system:user") {
        available.push("EMPLOYEE");
    }
    if proof.function("system:customer") {
        available.push("CUSTOMER");
    }
    let predicate = crate::permission_evaluation::member_visibility_sql(
        &proof,
        "m",
        "o",
        available.contains(&"EMPLOYEE"),
        available.contains(&"CUSTOMER"),
    )?;
    Ok((tx, predicate, proof, available))
}

pub(crate) async fn organization_tree_read<'a>(
    state: &'a crate::state::AppState,
    actor: &CurrentUser,
) -> Result<
    (
        Transaction<'a, Postgres>,
        crate::permission_evaluation::Evaluation,
    ),
    AppError,
> {
    let mut tx = state.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let proof = crate::permission_evaluation::load_system_in_tx(&mut tx, actor).await?;
    Ok((tx, proof))
}

pub(crate) const ROLE_ASSIGN: &str = "system:role:assign";
pub(crate) const ACCOUNT_WRITE: &str = "system:account:write";
pub(crate) const PASSWORD_RESET: &str = "system:account:reset-password";

pub(crate) fn permission(member_type: MemberType, writing: bool) -> &'static str {
    match (member_type, writing) {
        (MemberType::Employee, false) => "system:user",
        (MemberType::Employee, true) => "system:user:write",
        (MemberType::Customer, false) => "system:customer",
        (MemberType::Customer, true) => "system:customer:write",
    }
}

pub(crate) fn readable_types(
    permissions: &HashSet<String>,
    requested: Option<MemberType>,
) -> Result<Vec<&'static str>, AppError> {
    let candidates = requested.map_or_else(
        || vec![MemberType::Employee, MemberType::Customer],
        |kind| vec![kind],
    );
    let allowed: Vec<_> = candidates
        .into_iter()
        .filter(|kind| permissions.contains(permission(*kind, false)))
        .map(MemberType::as_str)
        .collect();
    if allowed.is_empty() {
        return Err(AppError::forbidden("无此成员类型的读取权限"));
    }
    Ok(allowed)
}

pub(crate) async fn require_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
    permission: &str,
) -> Result<(), AppError> {
    let rows = authorization::context_menu_rows_in_tx(tx, actor, None).await?;
    if !authorization::permissions_of(&rows).contains(permission) {
        return Err(AppError::forbidden(format!("无操作权限: {permission}")));
    }
    Ok(())
}

pub(crate) async fn require_account_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
    permission: &str,
) -> Result<(), AppError> {
    require_in_tx(tx, actor, permission).await?;
    let root: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM organizations o JOIN tenants t ON t.id=o.tenant_id \
         WHERE o.id=$1 AND t.id=$2 AND t.is_platform AND o.parent_id IS NULL)",
    )
    .bind(actor.org_id)
    .bind(actor.tenant_id)
    .fetch_one(&mut **tx)
    .await?;
    if !root {
        return Err(AppError::forbidden("仅平台根组织可管理全局账号"));
    }
    Ok(())
}

/// 只检查新增关系；移除或原样保留已有角色不要求重新获得其全部能力。
pub(crate) async fn require_role_assignment_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
    target: Uuid,
    added_roles: &[Uuid],
) -> Result<(), AppError> {
    require_in_tx(tx, actor, ROLE_ASSIGN).await?;
    if added_roles.is_empty() {
        return Ok(());
    }
    let platform_super_admin: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM users u JOIN organizations o ON o.id=$2 \
         JOIN tenants t ON t.id=o.tenant_id WHERE u.id=$1 AND u.is_super_admin \
         AND o.parent_id IS NULL AND t.id=$3 AND t.is_platform)",
    )
    .bind(actor.user_id)
    .bind(actor.org_id)
    .bind(actor.tenant_id)
    .fetch_one(&mut **tx)
    .await?;
    if !platform_super_admin {
        if target == actor.user_id {
            return Err(AppError::forbidden(
                "不能为自己新增角色，请由上级管理员分配",
            ));
        }
        let built_in: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM roles WHERE id=ANY($1) AND built_in)")
                .bind(added_roles)
                .fetch_one(&mut **tx)
                .await?;
        if built_in {
            return Err(AppError::forbidden("内置管理角色仅平台超级管理员可分配"));
        }
    }
    crate::grant_policy::ensure_roles_delegable_in_tx(tx, actor, added_roles).await
}

pub(crate) async fn is_actual_platform_root_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
) -> Result<bool, AppError> {
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM organizations o JOIN tenants t ON t.id=o.tenant_id WHERE o.id=$1 AND t.id=$2 AND t.is_platform AND o.parent_id IS NULL)")
        .bind(actor.org_id).bind(actor.tenant_id).fetch_one(&mut **tx).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn customer_reader_cannot_select_employees_or_gain_write_permissions() {
        let permissions = HashSet::from(["system:customer".to_owned()]);
        assert_eq!(
            readable_types(&permissions, None).unwrap(),
            vec!["CUSTOMER"]
        );
        assert!(readable_types(&permissions, Some(MemberType::Employee)).is_err());
        assert!(!permissions.contains(permission(MemberType::Customer, true)));
        assert!(!permissions.contains(ROLE_ASSIGN));
        assert!(!permissions.contains(ACCOUNT_WRITE));
    }

    #[test]
    fn an_omitted_type_is_the_union_of_read_permissions_only() {
        let permissions =
            HashSet::from(["system:user".to_owned(), "system:customer:write".to_owned()]);
        assert_eq!(
            readable_types(&permissions, None).unwrap(),
            vec!["EMPLOYEE"]
        );
        assert!(readable_types(&permissions, Some(MemberType::Customer)).is_err());
    }
}
