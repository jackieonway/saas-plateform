//! Authoritative platform functional-permission evaluation.
//! 本模块只计算
//! 角色→菜单/按钮/操作的功能权限与组织上限，不再产生任何数据行级过滤。
mod runtime;
mod store;
use crate::{error::AppError, util::hash};
use chrono::{DateTime, Utc};
pub(crate) use runtime::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct EmployeeBinding {
    pub user: Uuid,
    pub tenant: Uuid,
    pub organization: Uuid,
    pub member: Uuid,
    pub identity_version: i64,
    pub account_version: i64,
    pub session: Uuid,
    pub credential_expires: DateTime<Utc>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Principal {
    Employee(EmployeeBinding),
    Customer,
    Machine,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct TreeNode {
    id: Uuid,
    parent: Option<Uuid>,
}

fn expand(tree: &[TreeNode], roots: &BTreeSet<Uuid>, children: bool) -> BTreeSet<Uuid> {
    let mut adjacency = BTreeMap::<Uuid, Vec<Uuid>>::new();
    let mut result = BTreeSet::new();
    for node in tree {
        if roots.contains(&node.id) {
            result.insert(node.id);
        }
        if let Some(parent) = node.parent {
            adjacency.entry(parent).or_default().push(node.id);
        }
    }
    if children {
        let mut queue: Vec<_> = result.iter().copied().collect();
        while let Some(id) = queue.pop() {
            for child in adjacency.get(&id).into_iter().flatten() {
                if result.insert(*child) {
                    queue.push(*child);
                }
            }
        }
    }
    result
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Function {
    id: Uuid,
    code: String,
    #[serde(default)]
    label: Option<String>,
    roles: BTreeSet<Uuid>,
    within_ceiling: bool,
    requires: BTreeSet<Uuid>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Snapshot {
    deadline: DateTime<Utc>,
    platform_root: bool,
    tenant_root: bool,
    organization_kind: String,
    application_available: bool,
    native: bool,
    organizations: Vec<TreeNode>,
    functions: Vec<Function>,
    #[serde(default)]
    dependency_revision: serde_json::Value,
}

#[derive(Clone, Debug, Serialize)]
struct FunctionDecision {
    code: String,
    #[serde(default)]
    label: Option<String>,
    roles: BTreeSet<Uuid>,
    within_ceiling: bool,
    requires: BTreeSet<Uuid>,
    allowed: bool,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Evaluation {
    version: String,
    expires_at: DateTime<Utc>,
    binding: EmployeeBinding,
    application: Uuid,
    platform_root: bool,
    tenant_root: bool,
    ceiling: BTreeSet<Uuid>,
    functions: BTreeMap<Uuid, FunctionDecision>,
}

/// The evaluator receives server-registered operations, never a client's domain declaration.
#[derive(Clone, Copy)]
pub(crate) enum PlatformOperation {
    Applications,
    Menus,
    Settings,
    Tenants,
    TenantAuthorization,
}
impl PlatformOperation {
    fn function(self) -> &'static str {
        match self {
            Self::Applications => "system:application",
            Self::Menus => "system:menu",
            Self::Settings => "system:settings",
            Self::Tenants | Self::TenantAuthorization => "system:tenant",
        }
    }
}
impl Evaluation {
    pub(crate) fn version(&self) -> &str {
        &self.version
    }
    pub(crate) fn application(&self) -> Uuid {
        self.application
    }
    pub(crate) fn permitted_organizations(&self) -> BTreeSet<Uuid> {
        self.ceiling.clone()
    }
    pub(crate) fn expires_at(&self) -> DateTime<Utc> {
        self.expires_at
    }
    pub(crate) fn fresh(&self, now: DateTime<Utc>) -> bool {
        now < self.expires_at
    }
    pub(crate) fn function(&self, code: &str) -> bool {
        self.functions.values().any(|f| f.code == code && f.allowed)
    }
    pub(crate) fn permits_platform_operation(
        &self,
        operation: PlatformOperation,
        now: DateTime<Utc>,
    ) -> bool {
        self.fresh(now)
            && self.platform_root
            && self.function(operation.function())
            && (!matches!(operation, PlatformOperation::TenantAuthorization)
                || self.function("system:tenant:auth"))
    }
    /// Used only after trusted tenant-common registration. The initial registry is empty.
    pub(crate) fn permits_registered_tenant_operation(
        &self,
        tenant: Uuid,
        function: &str,
        now: DateTime<Utc>,
    ) -> bool {
        self.fresh(now)
            && self.tenant_root
            && tenant == self.binding.tenant
            && self.function(function)
    }
    /// Function results for a known application. Excluded and unsatisfied
    /// dependencies are absent, so this cannot bypass a personal restriction.
    pub(crate) fn allowed_functions(&self) -> BTreeSet<String> {
        self.functions
            .values()
            .filter(|f| f.allowed)
            .map(|f| f.code.clone())
            .collect()
    }
    /// 通知发布范围不再经过数据策略：具有发布功能且在组织上限内的组织均可发布。
    pub(crate) fn notification_organizations(
        &self,
        now: DateTime<Utc>,
    ) -> Result<(BTreeSet<Uuid>, bool), AppError> {
        if !self.fresh(now) {
            return Err(AppError::Unavailable);
        }
        if !self.function("notification:publish") {
            return Err(AppError::forbidden("无 notification:publish 操作权限"));
        }
        let organizations = self.ceiling.clone();
        let tenant_broadcast = self.platform_root
            && self.tenant_root
            && !organizations.is_empty()
            && organizations == self.ceiling;
        Ok((organizations, tenant_broadcast))
    }
}

fn evaluate(
    s: Snapshot,
    b: EmployeeBinding,
    app: Uuid,
    now: DateTime<Utc>,
) -> Result<Evaluation, AppError> {
    let deadline = s.deadline.min(b.credential_expires);
    if deadline <= now {
        return Err(AppError::Unavailable);
    }
    let version = hash::sha256_hex(
        &serde_json::to_string(&(
            "phase08-v2",
            b,
            app,
            &s.dependency_revision,
            &s.functions,
            (
                &s.organizations,
                s.application_available,
                s.platform_root,
                s.tenant_root,
                &s.organization_kind,
            ),
        ))
        .map_err(|_| AppError::Unavailable)?,
    );
    // Least fixed point: missing or cyclic prerequisites never grant access.
    let mut effective = BTreeSet::new();
    loop {
        let next: Vec<_> = s
            .functions
            .iter()
            .filter(|f| {
                s.application_available
                    && crate::grant_policy::permission_allowed(
                        &s.organization_kind,
                        s.platform_root,
                        &f.code,
                    )
                    && f.within_ceiling
                    && !f.roles.is_empty()
                    && !effective.contains(&f.id)
                    && f.requires.is_subset(&effective)
            })
            .map(|f| f.id)
            .collect();
        if next.is_empty() {
            break;
        }
        effective.extend(next);
    }
    let functions = s
        .functions
        .iter()
        .map(|f| {
            (
                f.id,
                FunctionDecision {
                    code: f.code.clone(),
                    label: f.label.clone(),
                    roles: f.roles.clone(),
                    within_ceiling: s.application_available
                        && crate::grant_policy::permission_allowed(
                            &s.organization_kind,
                            s.platform_root,
                            &f.code,
                        )
                        && f.within_ceiling,
                    requires: f.requires.clone(),
                    allowed: effective.contains(&f.id),
                },
            )
        })
        .collect();
    let ceiling = expand(&s.organizations, &BTreeSet::from([b.organization]), true);
    Ok(Evaluation {
        version,
        expires_at: deadline,
        binding: b,
        application: app,
        platform_root: s.native && s.platform_root,
        tenant_root: s.tenant_root,
        ceiling,
        functions,
    })
}

/// Bind the one employee context selected by the current platform session.
pub(crate) async fn employee_binding(
    state: &crate::state::AppState,
    actor: &crate::extractors::CurrentUser,
) -> Result<EmployeeBinding, AppError> {
    let row: Option<(Uuid, Uuid, Uuid, i64, i64, DateTime<Utc>)> = sqlx::query_as(
        "SELECT s.membership_id,s.tenant_id,s.organization_id,s.identity_version,s.account_version,s.expires_at \
         FROM platform_sessions s WHERE s.id=$1 AND s.user_id=$2 AND s.tenant_id=$3 \
         AND s.organization_id=$4 AND s.member_type='EMPLOYEE' AND platform_session_active(s.id)",
    )
    .bind(actor.session_id)
    .bind(actor.user_id)
    .bind(actor.tenant_id)
    .bind(actor.org_id)
    .fetch_optional(&state.pool)
    .await
    .map_err(|_| AppError::Unavailable)?;
    let (member, tenant, organization, identity_version, account_version, deadline) =
        row.ok_or_else(|| AppError::unauthorized("当前员工会话已失效"))?;
    Ok(EmployeeBinding {
        user: actor.user_id,
        tenant,
        organization,
        member,
        identity_version,
        account_version,
        session: actor.session_id,
        credential_expires: deadline,
    })
}

/// Each call makes a fresh authoritative read. No old decision is accepted as input.
pub(crate) async fn load(
    state: &crate::state::AppState,
    principal: Principal,
    app: Uuid,
) -> Result<Evaluation, AppError> {
    let Principal::Employee(binding) = principal else {
        return Err(AppError::forbidden("主体使用独立授权合同"));
    };
    let s = store::load(&state.pool, binding, app).await?;
    evaluate(s, binding, app, Utc::now())
}
