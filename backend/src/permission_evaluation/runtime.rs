use super::*;
use crate::extractors::CurrentUser;
use sqlx::{Postgres, Transaction};

pub(crate) async fn binding_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
) -> Result<EmployeeBinding, AppError> {
    let row: Option<(Uuid,i64,i64,DateTime<Utc>)> = sqlx::query_as("SELECT membership_id,identity_version,account_version,expires_at FROM platform_sessions WHERE id=$1 AND user_id=$2 AND tenant_id=$3 AND organization_id=$4 AND member_type='EMPLOYEE' AND platform_session_active(id)")
        .bind(actor.session_id).bind(actor.user_id).bind(actor.tenant_id).bind(actor.org_id).fetch_optional(&mut **tx).await.map_err(|_|AppError::Unavailable)?;
    let (member, identity_version, account_version, credential_expires) =
        row.ok_or_else(|| AppError::unauthorized("当前员工会话已失效"))?;
    Ok(EmployeeBinding {
        user: actor.user_id,
        tenant: actor.tenant_id,
        organization: actor.org_id,
        member,
        identity_version,
        account_version,
        session: actor.session_id,
        credential_expires,
    })
}

pub(crate) async fn load_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    principal: Principal,
    app: Uuid,
) -> Result<Evaluation, AppError> {
    let Principal::Employee(binding) = principal else {
        return Err(AppError::forbidden("主体使用独立授权合同"));
    };
    let snapshot = store::load_on(tx.as_mut(), binding, app).await?;
    evaluate(snapshot, binding, app, Utc::now())
}

pub(crate) async fn load_functions_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    principal: Principal,
    app: Uuid,
) -> Result<Evaluation, AppError> {
    load_in_tx(tx, principal, app).await
}

/// 平台内置应用（code='system'）的功能权限求值；列表与详情入口共用。
pub(crate) async fn load_system_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
) -> Result<Evaluation, AppError> {
    let binding = binding_in_tx(tx, actor).await?;
    let app: Uuid = sqlx::query_scalar("SELECT id FROM applications WHERE code='system'")
        .fetch_one(&mut **tx)
        .await
        .map_err(|_| AppError::Unavailable)?;
    load_in_tx(tx, Principal::Employee(binding), app).await
}

/// 重新读取当前功能权限，用于写事务提交前的版本漂移复核。
pub(crate) async fn revalidate(
    state: &crate::state::AppState,
    evaluation: &Evaluation,
) -> Result<(), AppError> {
    let snapshot = store::load(&state.pool, evaluation.binding, evaluation.application).await?;
    let current = evaluate(
        snapshot,
        evaluation.binding,
        evaluation.application,
        Utc::now(),
    )?;
    if !evaluation.fresh(Utc::now())
        || !current.fresh(Utc::now())
        || current.version != evaluation.version
    {
        return Err(AppError::Unavailable);
    }
    Ok(())
}

/// 列表可见范围：同租户 + 组织上限（当前组织子树）。不再叠加数据策略。
/// 功能权限仍按成员类型分别判断，缺少功能时该类型整体不可见。
pub(crate) fn member_visibility_sql(
    evaluation: &Evaluation,
    member: &str,
    org: &str,
    employee: bool,
    customer: bool,
) -> Result<String, AppError> {
    if !evaluation.fresh(Utc::now()) {
        return Err(AppError::Unavailable);
    }
    if ![member, org]
        .iter()
        .all(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'))
    {
        return Err(AppError::Unavailable);
    }
    let mut types = Vec::new();
    if employee && evaluation.function("system:user") {
        types.push(format!("({member}.member_type='EMPLOYEE')"));
    }
    if customer && evaluation.function("system:customer") {
        types.push(format!("({member}.member_type='CUSTOMER')"));
    }
    let ids = if evaluation.ceiling.is_empty() {
        "ARRAY[]::uuid[]".to_owned()
    } else {
        format!(
            "ARRAY[{}]::uuid[]",
            evaluation
                .ceiling
                .iter()
                .map(|id| format!("'{id}'"))
                .collect::<Vec<_>>()
                .join(",")
        )
    };
    Ok(format!(
        "({org}.tenant_id='{}'::uuid AND {org}.id=ANY({ids}) AND ({}))",
        evaluation.binding.tenant,
        if types.is_empty() {
            "false".to_owned()
        } else {
            types.join(" OR ")
        }
    ))
}

/// 组织可见范围：租户内当前组织子树，不再读取数据策略。
pub(crate) fn organization_scope_sql(
    evaluation: &Evaluation,
    org: &str,
) -> Result<String, AppError> {
    if !evaluation.fresh(Utc::now())
        || org.is_empty()
        || !org.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
    {
        return Err(AppError::Unavailable);
    }
    let ids = if evaluation.ceiling.is_empty() {
        "ARRAY[]::uuid[]".to_owned()
    } else {
        format!(
            "ARRAY[{}]::uuid[]",
            evaluation
                .ceiling
                .iter()
                .map(|id| format!("'{id}'"))
                .collect::<Vec<_>>()
                .join(",")
        )
    };
    Ok(format!(
        "(SELECT o.*, true AS selectable, false AS structural_only \
          FROM organizations o WHERE o.tenant_id='{}'::uuid AND o.id=ANY({ids}) AND org_chain_active(o.id))",
        evaluation.binding.tenant,
    ))
}

/// 资源凭证场景：目标身份独立读取，不借用调用方平台会话。
pub(crate) async fn load_target_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    target: &saas_platform_backend::membership_relations::Target,
    app: Uuid,
    deadline: DateTime<Utc>,
) -> Result<Evaluation, AppError> {
    let row: Option<(Uuid, i64, i64)> = sqlx::query_as(
        "SELECT m.user_id,m.identity_version,u.session_version FROM memberships m \
         JOIN users u ON u.id=m.user_id JOIN organizations o ON o.id=m.organization_id \
         WHERE m.id=$1 AND m.organization_id=$2 AND o.tenant_id=$3 \
         AND m.member_type='EMPLOYEE' AND m.status='ENABLED' AND u.status='ENABLED'",
    )
    .bind(target.membership_id)
    .bind(target.organization_id)
    .bind(target.tenant_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AppError::Unavailable)?;
    let (user, identity_version, account_version) =
        row.ok_or_else(|| AppError::not_found("有效目标成员不存在"))?;
    let binding = EmployeeBinding {
        user,
        tenant: target.tenant_id,
        organization: target.organization_id,
        member: target.membership_id,
        identity_version,
        account_version,
        session: Uuid::nil(),
        credential_expires: deadline,
    };
    let snapshot = store::load_on(tx.as_mut(), binding, app).await?;
    evaluate(snapshot, binding, app, Utc::now())
}
