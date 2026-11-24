use crate::{
    data_policies::model::{Allow, Condition, DepartmentRelation},
    error::AppError,
    util::uuid7,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Function {
    pub application_id: Uuid,
    pub permission_id: Uuid,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Restriction {
    pub application_id: Uuid,
    pub resource: String,
    pub action: String,
    pub disabled: bool,
    #[serde(deserialize_with = "explicit_option")]
    #[sqlx(json(nullable))]
    pub retain: Option<Allow>,
    #[serde(deserialize_with = "explicit_option")]
    #[sqlx(json(nullable))]
    pub exclude: Option<Allow>,
}

fn explicit_option<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    Option::deserialize(d)
}

impl Restriction {
    pub fn key(&self) -> (Uuid, &str, &str) {
        (self.application_id, &self.resource, &self.action)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Configuration {
    pub function_exclusions: Vec<Function>,
    pub data_restrictions: Vec<Restriction>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Request {
    pub expected_version: String,
    pub operation_id: Uuid,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_token: Option<String>,
    pub function_exclusions: Vec<Function>,
    pub data_restrictions: Vec<Restriction>,
}

impl Request {
    pub fn parse(value: Value) -> Result<Self, AppError> {
        let mut r: Self = serde_json::from_value(value).map_err(|_| {
            AppError::bad_request("收缩请求须包含完整集合及显式 retain/exclude，且字段必须合法")
        })?;
        if r.reason.chars().any(char::is_control) {
            return Err(AppError::bad_request("原因不能包含控制字符"));
        }
        r.reason = r.reason.trim().into();
        if r.expected_version.len() != 64
            || !r
                .expected_version
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || !uuid7::is_uuid_v7(r.operation_id)
            || r.reason.is_empty()
            || r.reason.chars().count() > 500
            || r.function_exclusions.len() > 128
            || r.data_restrictions.len() > 128
        {
            return Err(AppError::bad_request(
                "收缩版本、操作编号、原因或条数不合法",
            ));
        }
        r.function_exclusions.sort_unstable();
        if r.function_exclusions.windows(2).any(|w| w[0] == w[1])
            || r.function_exclusions.iter().any(|f| {
                !uuid7::is_uuid_v7(f.application_id) || !uuid7::is_uuid_v7(f.permission_id)
            })
        {
            return Err(AppError::bad_request("重复或无效的逻辑功能"));
        }
        r.data_restrictions
            .sort_unstable_by(|a, b| a.key().cmp(&b.key()));
        if r.data_restrictions
            .windows(2)
            .any(|w| w[0].key() == w[1].key())
        {
            return Err(AppError::bad_request("重复资源操作"));
        }
        for entry in &r.data_restrictions {
            if !uuid7::is_uuid_v7(entry.application_id)
                || !crate::data_policies::supports_native_resource(&entry.resource, &entry.action)
            {
                return Err(AppError::bad_request("资源操作未登记个人收缩能力"));
            }
            for allow in entry.retain.iter().chain(&entry.exclude) {
                if allow.any_of.iter().flat_map(|g| &g.all_of).any(|c| {
                    matches!(
                        c,
                        Condition::DepartmentRelation {
                            relation: DepartmentRelation::Assignment
                                | DepartmentRelation::AssignmentSubtree,
                            ..
                        }
                    )
                }) {
                    return Err(AppError::bad_request("个人收缩没有任职部门上下文"));
                }
                crate::data_policies::model::validate(
                    &[crate::data_policies::model::Rule {
                        resource: entry.resource.clone(),
                        action: entry.action.clone(),
                        allow: allow.clone(),
                    }],
                    true,
                )?;
            }
        }
        Ok(r)
    }
    pub fn configuration(&self) -> Configuration {
        Configuration {
            function_exclusions: self.function_exclusions.clone(),
            data_restrictions: self.data_restrictions.clone(),
        }
    }
}

pub(super) struct Plan {
    pub after: Configuration,
    pub changes: Value,
    pub may_expand: bool,
}

pub(super) fn plan(before: &Configuration, after: Configuration) -> Plan {
    let old: BTreeSet<_> = before.function_exclusions.iter().collect();
    let new: BTreeSet<_> = after.function_exclusions.iter().collect();
    let restored: Vec<_> = old.difference(&new).copied().collect();
    let removed: Vec<_> = new.difference(&old).copied().collect();
    let mut may_expand = !restored.is_empty();
    let a: BTreeMap<_, _> = before
        .data_restrictions
        .iter()
        .map(|r| (r.key(), r))
        .collect();
    let b: BTreeMap<_, _> = after
        .data_restrictions
        .iter()
        .map(|r| (r.key(), r))
        .collect();
    let mut data = Vec::new();
    for (app, resource, action) in a.keys().chain(b.keys()).copied().collect::<BTreeSet<_>>() {
        let key = (app, resource, action);
        let (old, new) = (a.get(&key).copied(), b.get(&key).copied());
        if old == new {
            continue;
        }
        let old_disabled = old.is_some_and(|r| r.disabled);
        let new_disabled = new.is_some_and(|r| r.disabled);
        let old_retain = old.and_then(|r| r.retain.as_ref());
        let new_retain = new.and_then(|r| r.retain.as_ref());
        let old_exclude = old.and_then(|r| r.exclude.as_ref());
        let new_exclude = new.and_then(|r| r.exclude.as_ref());
        let expands = old.is_some()
            && (new.is_none()
                || old_disabled && !new_disabled
                || old_retain.is_some() && old_retain != new_retain
                || old_exclude.is_some() && old_exclude != new_exclude);
        may_expand |= expands;
        data.push(json!({"applicationId":app,"resource":resource,"action":action,"removed":new.is_none(),"disabledBefore":old_disabled,"disabledAfter":new_disabled,"retainRemoved":old_retain.is_some()&&new_retain.is_none(),"excludeRemoved":old_exclude.is_some()&&new_exclude.is_none(),"before":old,"after":new,"mayExpand":expands}));
    }
    let changes = json!({"functionExcluded":removed,"functionRestored":restored,"data":data,"clearsFunctionExclusions":!old.is_empty()&&new.is_empty(),"clearsDataRestrictions":!a.is_empty()&&b.is_empty()});
    Plan {
        after,
        changes,
        may_expand,
    }
}
