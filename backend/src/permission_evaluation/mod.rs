//! Authoritative platform authorization evaluation. No cache fallback or legacy grant source.
mod runtime;
mod store;
use crate::{
    data_policies::model::{self, Allow, Condition, DepartmentRelation, OrganizationRelation},
    error::AppError,
    util::hash,
};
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MemberKind {
    Employee,
    Customer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QueryPerspective {
    Origin,
    CurrentAssignment,
    Union,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QueryPerspectiveBinding<'a> {
    Origin(&'a Predicate),
    CurrentAssignment(&'a Predicate),
    Union(&'a Predicate, &'a Predicate),
}

/// Produced by a trusted row adapter, with effective direct departments as of the read.
pub(crate) struct MemberRow {
    pub member: Uuid,
    pub tenant: Uuid,
    pub organization: Uuid,
    pub kind: MemberKind,
    pub departments: BTreeSet<Uuid>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) enum Atom {
    Organizations(BTreeSet<Uuid>),
    Departments(BTreeSet<Uuid>),
    SelfMember(Uuid),
}
/// Disjunction of conjunctions. An empty expression matches nothing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Predicate(Vec<Vec<Atom>>);
impl Predicate {
    fn organizations(&self) -> BTreeSet<Uuid> {
        self.0
            .iter()
            .filter(|group| {
                group
                    .iter()
                    .all(|atom| matches!(atom, Atom::Organizations(_)))
            })
            .flat_map(|group| group.iter())
            .filter_map(|atom| match atom {
                Atom::Organizations(ids) => Some(ids),
                _ => None,
            })
            .flat_map(|ids| ids.iter().copied())
            .collect()
    }
    /// 双轨查询选择器：同一策略谓词必须按视角绑定到指定归属字段，
    /// 不能由调用方在报表/导出路径自由替换或扩大范围。
    pub(crate) fn bind_query_perspective(
        &self,
        perspective: QueryPerspective,
    ) -> QueryPerspectiveBinding<'_> {
        match perspective {
            QueryPerspective::Origin => QueryPerspectiveBinding::Origin(self),
            QueryPerspective::CurrentAssignment => QueryPerspectiveBinding::CurrentAssignment(self),
            QueryPerspective::Union => QueryPerspectiveBinding::Union(self, self),
        }
    }
    fn matches(&self, row: &MemberRow) -> bool {
        self.0.iter().any(|group| {
            !group.is_empty()
                && group.iter().all(|atom| match atom {
                    Atom::Organizations(ids) => ids.contains(&row.organization),
                    Atom::Departments(ids) => {
                        row.kind == MemberKind::Employee && !row.departments.is_disjoint(ids)
                    }
                    Atom::SelfMember(id) => row.kind == MemberKind::Employee && row.member == *id,
                })
        })
    }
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
    excluded: bool,
    requires: BTreeSet<Uuid>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Source {
    assignment: Uuid,
    position: Uuid,
    department: Option<Uuid>,
    policy: Uuid,
    revision: i64,
    rule: model::Rule,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Restriction {
    resource: String,
    action: String,
    disabled: bool,
    retain: Option<Allow>,
    exclude: Option<Allow>,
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
    departments: Vec<TreeNode>,
    member_departments: BTreeSet<Uuid>,
    functions: Vec<Function>,
    sources: Vec<Source>,
    restrictions: Vec<Restriction>,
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
    excluded: bool,
    requires: BTreeSet<Uuid>,
    allowed: bool,
}
#[derive(Clone, Debug, Serialize)]
struct BoundSource {
    assignment: Uuid,
    position: Uuid,
    department: Option<Uuid>,
    policy: Uuid,
    revision: i64,
    predicate: Predicate,
    rule: model::Rule,
}
#[derive(Clone, Debug, Default, Serialize)]
struct DataDecision {
    sources: Vec<BoundSource>,
    disabled: bool,
    retain: Option<Predicate>,
    exclude: Option<Predicate>,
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
    data: BTreeMap<String, BTreeMap<String, DataDecision>>,
    native: bool,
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
        let decision = self.data.get("notification").and_then(|a| a.get("publish"));
        let organizations = self
            .ceiling
            .iter()
            .copied()
            .filter(|org| {
                let row = MemberRow {
                    member: self.binding.member,
                    tenant: self.binding.tenant,
                    organization: *org,
                    kind: MemberKind::Employee,
                    departments: BTreeSet::new(),
                };
                decision.is_some_and(|d| {
                    !d.disabled
                        && d.sources.iter().any(|s| s.predicate.matches(&row))
                        && d.retain.as_ref().is_none_or(|p| p.matches(&row))
                        && !d.exclude.as_ref().is_some_and(|p| p.matches(&row))
                })
            })
            .collect::<BTreeSet<_>>();
        let tenant_broadcast = self.platform_root
            && self.tenant_root
            && !organizations.is_empty()
            && organizations == self.ceiling;
        Ok((organizations, tenant_broadcast))
    }
    pub(crate) fn expires_at(&self) -> DateTime<Utc> {
        self.expires_at
    }
    fn fresh(&self, now: DateTime<Utc>) -> bool {
        now < self.expires_at
    }
    fn function(&self, code: &str) -> bool {
        self.functions.values().any(|f| f.code == code && f.allowed)
    }
    pub(crate) fn permits_member_read(&self, row: &MemberRow, now: DateTime<Utc>) -> bool {
        let (resource, function) = match row.kind {
            MemberKind::Employee => ("employee-member", "system:user"),
            MemberKind::Customer => ("customer-member", "system:customer"),
        };
        self.fresh(now)
            && self.function(function)
            && row.tenant == self.binding.tenant
            && self.ceiling.contains(&row.organization)
            && self
                .data
                .get(resource)
                .and_then(|actions| actions.get("read"))
                .is_some_and(|d| {
                    !d.disabled
                        && d.sources.iter().any(|s| s.predicate.matches(row))
                        && d.retain.as_ref().is_none_or(|r| r.matches(row))
                        && !d.exclude.as_ref().is_some_and(|e| e.matches(row))
                })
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
}

fn bind(
    allow: &Allow,
    s: &Snapshot,
    b: EmployeeBinding,
    department: Option<Uuid>,
    personal: bool,
) -> Result<Predicate, AppError> {
    let own = BTreeSet::from([b.organization]);
    let mut groups = Vec::new();
    for group in &allow.any_of {
        let mut atoms = Vec::new();
        for condition in &group.all_of {
            atoms.push(match condition {
                Condition::OrganizationRelation { relation } => Atom::Organizations(expand(
                    &s.organizations,
                    &own,
                    !matches!(relation, OrganizationRelation::Current),
                )),
                Condition::OrganizationSet { items } => Atom::Organizations(
                    items
                        .iter()
                        .flat_map(|item| {
                            expand(
                                &s.organizations,
                                &BTreeSet::from([item.id]),
                                item.include_descendants,
                            )
                        })
                        .collect(),
                ),
                Condition::DepartmentRelation { relation, .. } => {
                    let bound = BTreeSet::from_iter(department);
                    let roots = match relation {
                        DepartmentRelation::Member | DepartmentRelation::MemberSubtrees => {
                            &s.member_departments
                        }
                        _ if personal => return Err(AppError::Unavailable),
                        _ => &bound,
                    };
                    Atom::Departments(expand(
                        &s.departments,
                        roots,
                        matches!(
                            relation,
                            DepartmentRelation::MemberSubtrees
                                | DepartmentRelation::AssignmentSubtree
                        ),
                    ))
                }
                Condition::DepartmentSet { items, .. } => Atom::Departments(
                    items
                        .iter()
                        .flat_map(|item| {
                            expand(
                                &s.departments,
                                &BTreeSet::from([item.id]),
                                item.include_descendants,
                            )
                        })
                        .collect(),
                ),
                Condition::SubjectRelation { .. } => Atom::SelfMember(b.member),
            });
        }
        groups.push(atoms);
    }
    Ok(Predicate(groups))
}

fn evaluate(
    s: Snapshot,
    b: EmployeeBinding,
    app: Uuid,
    capabilities: &serde_json::Value,
    now: DateTime<Utc>,
) -> Result<Evaluation, AppError> {
    let deadline = s.deadline.min(b.credential_expires);
    if deadline <= now {
        return Err(AppError::Unavailable);
    }
    let version = hash::sha256_hex(
        &serde_json::to_string(&(
            "phase08-v1",
            b,
            app,
            capabilities,
            &s.dependency_revision,
            &s.functions,
            &s.sources,
            &s.restrictions,
            (
                &s.organizations,
                &s.departments,
                &s.member_departments,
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
                    && !f.excluded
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
                    excluded: f.excluded,
                    requires: f.requires.clone(),
                    allowed: effective.contains(&f.id),
                },
            )
        })
        .collect();
    let mut data = BTreeMap::<String, BTreeMap<String, DataDecision>>::new();

    for source in &s.sources {
        model::validate(&[source.rule.clone()], s.native).map_err(|_| AppError::Unavailable)?;
        if !s.native {
            let scope = resource_rule_scope(&source.rule)?;
            let registered: crate::data_grants::policy::Policy =
                serde_json::from_value(capabilities.clone()).map_err(|_| AppError::Unavailable)?;
            let capability = registered
                .operation(app, &source.rule.resource, &source.rule.action)
                .ok_or(AppError::Unavailable)?;
            if scope != "DENY" && !capability.scopes.iter().any(|s| s.as_str() == scope) {
                return Err(AppError::Unavailable);
            }
        }
        let predicate = bind(&source.rule.allow, &s, b, source.department, false)?;
        let decision = data
            .entry(source.rule.resource.clone())
            .or_default()
            .entry(source.rule.action.clone())
            .or_default();
        decision.sources.push(BoundSource {
            assignment: source.assignment,
            position: source.position,
            department: source.department,
            policy: source.policy,
            revision: source.revision,
            predicate,
            rule: source.rule.clone(),
        });
    }
    for r in &s.restrictions {
        let compile = |allow: &Allow| {
            validate_allow(&r.resource, &r.action, allow)?;
            bind(allow, &s, b, None, true)
        };
        validate_allow(&r.resource, &r.action, &Allow { any_of: vec![] })?;
        let decision = data
            .entry(r.resource.clone())
            .or_default()
            .entry(r.action.clone())
            .or_default();
        decision.disabled = r.disabled;
        decision.retain = r.retain.as_ref().map(compile).transpose()?;
        decision.exclude = r.exclude.as_ref().map(compile).transpose()?;
    }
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
        data,
        native: s.native,
    })
}
fn validate_allow(resource: &str, action: &str, allow: &Allow) -> Result<(), AppError> {
    model::validate(
        &[model::Rule {
            resource: resource.into(),
            action: action.into(),
            allow: allow.clone(),
        }],
        true,
    )
    .map_err(|_| AppError::Unavailable)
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
    let capabilities =
        serde_json::to_value(&state.config.data_grant_policy).map_err(|_| AppError::Unavailable)?;
    evaluate(s, binding, app, &capabilities, Utc::now())
}
#[cfg(test)]
mod tests;
