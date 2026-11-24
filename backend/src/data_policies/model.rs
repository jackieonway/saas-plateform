use crate::error::AppError;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Rule {
    pub resource: String,
    pub action: String,
    pub allow: Allow,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Allow {
    pub any_of: Vec<Group>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Group {
    pub all_of: Vec<Condition>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
pub(crate) enum Condition {
    #[serde(rename = "ORGANIZATION_RELATION")]
    OrganizationRelation { relation: OrganizationRelation },
    #[serde(rename = "ORGANIZATION_SET")]
    OrganizationSet { items: Vec<Object> },
    #[serde(rename = "DEPARTMENT_RELATION")]
    DepartmentRelation {
        relation: DepartmentRelation,
        target: DepartmentTarget,
    },
    #[serde(rename = "DEPARTMENT_SET")]
    DepartmentSet {
        items: Vec<Object>,
        target: DepartmentTarget,
    },
    #[serde(rename = "SUBJECT_RELATION")]
    SubjectRelation { relation: SubjectRelation },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum OrganizationRelation {
    #[serde(rename = "CURRENT_ORG")]
    Current,
    #[serde(rename = "CURRENT_ORG_SUBTREE")]
    Subtree,
    #[serde(rename = "TENANT_WITHIN_CEILING")]
    Tenant,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum DepartmentRelation {
    #[serde(rename = "MEMBER_DEPARTMENTS")]
    Member,
    #[serde(rename = "MEMBER_DEPARTMENT_SUBTREES")]
    MemberSubtrees,
    #[serde(rename = "ASSIGNMENT_DEPARTMENT")]
    Assignment,
    #[serde(rename = "ASSIGNMENT_DEPARTMENT_SUBTREE")]
    AssignmentSubtree,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum DepartmentTarget {
    #[serde(rename = "MEMBER_DEPARTMENTS")]
    Member,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum SubjectRelation {
    #[serde(rename = "MEMBER_SELF")]
    Member,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Object {
    pub id: Uuid,
    pub include_descendants: bool,
}

pub(crate) fn validate(rules: &[Rule], native: bool) -> Result<(), AppError> {
    let fail = || AppError::bad_request("策略条件、资源操作或数量不合法");
    if rules.len() > 128 {
        return Err(fail());
    }
    let mut pairs = HashSet::new();
    for rule in rules {
        if !pairs.insert((&rule.resource, &rule.action)) || rule.allow.any_of.len() > 16 {
            return Err(fail());
        }
        if !native && (rule.resource.is_empty() || rule.action.is_empty()) {
            return Err(fail());
        }
        if native && !super::supports_native_resource(&rule.resource, &rule.action) {
            return Err(fail());
        }
        for group in &rule.allow.any_of {
            if group.all_of.is_empty() || group.all_of.len() > 16 {
                return Err(fail());
            }
            for condition in &group.all_of {
                if rule.resource == "notification"
                    && !matches!(
                        condition,
                        Condition::OrganizationRelation { .. } | Condition::OrganizationSet { .. }
                    )
                {
                    return Err(fail());
                }
                if !native && !matches!(condition, Condition::OrganizationRelation { .. }) {
                    return Err(AppError::bad_request("该消费者资源未登记此条件能力"));
                }
                if matches!(
                    condition,
                    Condition::DepartmentRelation { .. } | Condition::DepartmentSet { .. }
                ) {
                    // 部门条件只接受已经登记、可解析成员 department_id 的链路。
                    // 当前消费者目录仅登记员工成员；客户成员没有可靠部门来源，
                    // 外部业务链路（如“客户→负责人→部门”）未在本平台登记前不开放。
                    if rule.resource != "employee-member"
                        || !super::query_catalog::supports(&rule.resource, &rule.action)
                    {
                        return Err(fail());
                    }
                }
                if let Condition::OrganizationSet { items }
                | Condition::DepartmentSet { items, .. } = condition
                {
                    let mut ids = HashSet::new();
                    if items.len() > 256
                        || items
                            .iter()
                            .any(|o| !crate::util::uuid7::is_uuid_v7(o.id) || !ids.insert(o.id))
                    {
                        return Err(fail());
                    }
                }
            }
        }
    }
    Ok(())
}

// A single organization scope is provable against the fixed legacy projection.
// Mixed scopes across policies have no proof and are blocked at association.
pub(super) fn organization_scope(rule: &Rule) -> Result<&'static str, AppError> {
    if rule.allow.any_of.is_empty() {
        return Ok("DENY");
    }
    let mut scope = None;
    for group in &rule.allow.any_of {
        if group.all_of.len() != 1 {
            return Err(AppError::conflict("消费者无法等价表达条件交集"));
        }
        let next = match group.all_of[0] {
            Condition::OrganizationRelation {
                relation: OrganizationRelation::Current,
            } => "ORG",
            Condition::OrganizationRelation {
                relation: OrganizationRelation::Subtree,
            } => "ORG_SUBTREE",
            Condition::OrganizationRelation {
                relation: OrganizationRelation::Tenant,
            } => "TENANT",
            _ => return Err(AppError::conflict("消费者无法等价表达此条件")),
        };
        if scope.is_some_and(|old| old != next) {
            return Err(AppError::conflict("消费者无法证明混合范围等价"));
        }
        scope = Some(next);
    }
    Ok(scope.unwrap_or("DENY"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn rejects_unknown_empty_recursive_and_unimplemented_conditions() {
        let rule = |allow| json!({"resource":"employee-member","action":"read","allow":allow});
        for allow in [
            json!({"anyOf":[{"allOf":[]}]}),
            json!({"anyOf":[{"allOf":[{"type":"SQL","sql":"true"}]}]}),
            json!({"anyOf":[{"allOf":[{"anyOf":[]}]}]}),
        ] {
            let result = serde_json::from_value::<Rule>(rule(allow));
            assert!(result
                .map(|r| validate(&[r], true).is_err())
                .unwrap_or(true));
        }
        let r:Rule=serde_json::from_value(rule(json!({"anyOf":[{"allOf":[{"type":"DEPARTMENT_RELATION","relation":"ASSIGNMENT_DEPARTMENT","target":"MEMBER_DEPARTMENTS"}]}]}))).unwrap();
        assert!(validate(&[r.clone()], true).is_ok());
        assert!(validate(&[r], false).is_err());
        let customer=serde_json::from_value::<Rule>(json!({"resource":"customer-member","action":"read","allow":{"anyOf":[{"allOf":[{"type":"DEPARTMENT_RELATION","relation":"MEMBER_DEPARTMENTS","target":"MEMBER_DEPARTMENTS"}]}]}})).unwrap();
        assert!(validate(&[customer], true).is_err());
    }
    #[test]
    fn published_pairs_are_unique_and_legacy_mixed_scopes_fail_closed() {
        let r:Rule=serde_json::from_value(json!({"resource":"employee-member","action":"read","allow":{"anyOf":[{"allOf":[{"type":"ORGANIZATION_RELATION","relation":"CURRENT_ORG"}]},{"allOf":[{"type":"ORGANIZATION_RELATION","relation":"CURRENT_ORG_SUBTREE"}]}]}})).unwrap();
        assert!(validate(&[r.clone(), r.clone()], true).is_err());
        assert!(organization_scope(&r).is_err());
    }
}
