//! 查询接口后台注册表：平台内部接口由代码声明，外部接口由受控应用声明生成。
use uuid::Uuid;

use crate::data_grants::policy::ApplicationPolicy;

pub(crate) const LIST: &str = "read";
pub(crate) const DETAIL: &str = "detail";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QueryEndpointDefinition {
    pub resource: &'static str,
    pub action: &'static str,
    pub method: &'static str,
    pub path: &'static str,
    pub menu_path: &'static str,
    pub name: &'static str,
    pub conditions: &'static [&'static str],
    pub binding: &'static str,
    pub member_type: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QueryCandidate {
    pub application_id: Uuid,
    pub application_code: String,
    pub resource: String,
    pub action: String,
    pub method: String,
    pub path: String,
    pub menu_path: String,
    pub name: String,
    pub conditions: Vec<String>,
    pub binding: String,
    pub member_type: Option<String>,
    pub implemented: bool,
    pub configurable: bool,
}

pub(super) fn native_definitions() -> &'static [QueryEndpointDefinition] {
    &[
        QueryEndpointDefinition {
            resource: "employee-member",
            action: LIST,
            method: "GET",
            path: "/api/memberships",
            menu_path: "/system/users",
            name: "员工列表查询",
            conditions: &[
                "ORGANIZATION_RELATION",
                "ORGANIZATION_SET",
                "SUBJECT_RELATION",
                "DEPARTMENT_RELATION",
                "DEPARTMENT_SET",
            ],
            binding: "membership:EMPLOYEE",
            member_type: Some("EMPLOYEE"),
        },
        QueryEndpointDefinition {
            resource: "employee-member",
            action: DETAIL,
            method: "GET",
            path: "/api/memberships/{id}",
            menu_path: "/system/users",
            name: "员工详情查询",
            conditions: &[
                "ORGANIZATION_RELATION",
                "ORGANIZATION_SET",
                "SUBJECT_RELATION",
                "DEPARTMENT_RELATION",
                "DEPARTMENT_SET",
            ],
            binding: "membership:EMPLOYEE",
            member_type: Some("EMPLOYEE"),
        },
        QueryEndpointDefinition {
            resource: "customer-member",
            action: LIST,
            method: "GET",
            path: "/api/memberships",
            menu_path: "/system/customers",
            name: "客户列表查询",
            conditions: &[
                "ORGANIZATION_RELATION",
                "ORGANIZATION_SET",
                "SUBJECT_RELATION",
            ],
            binding: "membership:CUSTOMER",
            member_type: Some("CUSTOMER"),
        },
        QueryEndpointDefinition {
            resource: "customer-member",
            action: DETAIL,
            method: "GET",
            path: "/api/memberships/{id}",
            menu_path: "/system/customers",
            name: "客户详情查询",
            conditions: &[
                "ORGANIZATION_RELATION",
                "ORGANIZATION_SET",
                "SUBJECT_RELATION",
            ],
            binding: "membership:CUSTOMER",
            member_type: Some("CUSTOMER"),
        },
    ]
}

pub(super) fn native_resources() -> Vec<serde_json::Value> {
    native_definitions()
        .iter()
        .map(|definition| {
            serde_json::json!({
                "resource": definition.resource,
                "action": definition.action,
                "conditions": definition.conditions,
                "binding": definition.binding,
                "query": {
                    "name": definition.name,
                    "method": definition.method,
                    "path": definition.path,
                    "memberType": definition.member_type,
                }
            })
        })
        .collect()
}

pub(super) fn native_candidates(application_id: Uuid) -> Vec<QueryCandidate> {
    native_definitions()
        .iter()
        .map(|definition| QueryCandidate {
            application_id,
            application_code: "system".to_owned(),
            resource: definition.resource.to_owned(),
            action: definition.action.to_owned(),
            method: definition.method.to_owned(),
            path: definition.path.to_owned(),
            menu_path: definition.menu_path.to_owned(),
            name: definition.name.to_owned(),
            conditions: definition
                .conditions
                .iter()
                .map(|value| (*value).to_owned())
                .collect(),
            binding: definition.binding.to_owned(),
            member_type: definition.member_type.map(str::to_owned),
            implemented: true,
            configurable: true,
        })
        .collect()
}

pub(super) fn external_candidates(
    application_id: Uuid,
    application_code: &str,
    application: Option<&ApplicationPolicy>,
) -> Vec<QueryCandidate> {
    application
        .into_iter()
        .flat_map(|policy| policy.queries.iter())
        .filter_map(|query| {
            let declared = policy_capability(application, &query.resource, &query.action);
            if !declared? {
                return None;
            }
            Some(QueryCandidate {
                application_id,
                application_code: application_code.to_owned(),
                resource: query.resource.clone(),
                action: query.action.clone(),
                method: query.method.clone(),
                path: query.path.clone(),
                menu_path: query.menu_path.clone(),
                name: query.name.clone(),
                conditions: vec!["ORGANIZATION_RELATION".to_owned()],
                binding: "external-projection".to_owned(),
                member_type: None,
                implemented: true,
                configurable: true,
            })
        })
        .collect()
}

fn policy_capability(
    application: Option<&ApplicationPolicy>,
    resource: &str,
    action: &str,
) -> Option<bool> {
    Some(
        application?
            .capabilities
            .iter()
            .any(|capability| capability.resource == resource && capability.action == action),
    )
}

pub(super) fn candidates(
    application_id: Uuid,
    application_code: &str,
    application: Option<&ApplicationPolicy>,
) -> Vec<QueryCandidate> {
    if application_code == "system" {
        native_candidates(application_id)
    } else {
        external_candidates(application_id, application_code, application)
    }
}

pub(crate) fn native_binding(resource: &str, action: &str) -> Option<&'static str> {
    native_definitions()
        .iter()
        .find(|definition| definition.resource == resource && definition.action == action)
        .map(|definition| definition.binding)
}

pub(crate) fn supports(resource: &str, action: &str) -> bool {
    native_binding(resource, action).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn each_native_menu_query_has_an_independent_policy_key() {
        let candidates = native_candidates(Uuid::now_v7());
        assert_eq!(candidates.len(), 4);
        let mut pairs = std::collections::BTreeSet::new();
        for candidate in &candidates {
            assert!(pairs.insert((candidate.resource.clone(), candidate.action.clone())));
            assert_eq!(candidate.method, "GET");
            assert!(candidate.implemented && candidate.configurable);
        }
        assert!(!supports("employee-member", "write"));
        assert!(!supports("unknown", LIST));
    }

    #[test]
    fn external_query_candidates_require_matching_capability() {
        let application_id = Uuid::now_v7();
        let policy = ApplicationPolicy {
            application_id,
            catalog_maintainers: vec![],
            catalog_verifiers: vec![],
            capabilities: vec![crate::data_grants::policy::Capability {
                resource: "ticket".to_owned(),
                action: "read".to_owned(),
                scopes: vec![crate::data_grants::policy::GrantScope::Org],
            }],
            queries: vec![crate::data_grants::policy::QueryEndpoint {
                menu_path: "/tickets".to_owned(),
                name: "工单列表查询".to_owned(),
                method: "GET".to_owned(),
                path: "/api/tickets".to_owned(),
                resource: "ticket".to_owned(),
                action: "read".to_owned(),
            }],
            member_lookups: vec![],
            organization_lookups: vec![],
        };
        let candidates = external_candidates(application_id, "tickets", Some(&policy));
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].binding, "external-projection");

        let mut invalid = policy;
        invalid.queries[0].action = "write".to_owned();
        assert!(external_candidates(application_id, "tickets", Some(&invalid)).is_empty());
        let _ = json!({});
    }
}
