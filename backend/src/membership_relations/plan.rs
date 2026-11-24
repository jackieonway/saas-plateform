//! Deterministic complete-target planning. No database, HTTP or implicit authorization.
use super::{Department, PositionAssignment, Role, Snapshot};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use uuid::Uuid;

/// Supported member subresources; future policy operations are not accepted here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    /// Employee direct departments.
    #[serde(rename = "departments")]
    Departments,
    /// Stable positions bound separately to departments.
    #[serde(rename = "position-assignments")]
    Positions,
    /// Current member's explicitly assigned roles.
    #[serde(rename = "roles")]
    Roles,
}
impl Kind {
    /// Stable route and receipt discriminator.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Departments => "departments",
            Self::Positions => "position-assignments",
            Self::Roles => "roles",
        }
    }
}

/// Complete desired configuration; omitted items are ended, not silently retained.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    /// Opaque aggregate version returned by GET.
    pub expected_version: String,
    /// Stable idempotent operation identity.
    pub operation_id: Uuid,
    /// Required by save, absent in preview.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_token: Option<String>,
    /// Explicit human change reason.
    pub reason: String,
    /// Strictly typed by the selected subresource during planning.
    pub items: Vec<Value>,
    /// Departments require this complete acknowledgement; other kinds reject it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_position_assignment_ids: Option<Vec<Uuid>>,
}

/// A caller-visible validation failure. Conflict requires reading/reviewing again.
#[derive(Debug, thiserror::Error)]
pub enum PlanError {
    /// Unsupported shape, identity or interval.
    #[error("{0}")]
    Invalid(String),
    /// Ended history or dependent assignments no longer match the request.
    #[error("{0}")]
    Conflict(String),
}

/// Full before/after sets and the canonical request to bind to the preview.
pub struct Plan {
    /// Persisted history plus the resulting current/future configuration.
    pub after: Snapshot,
    /// Explicit assignment endings to be acknowledged before save.
    pub affected_assignments: Vec<Uuid>,
    /// Timestamp-normalized complete request, with preview credential removed.
    pub request: Request,
}

trait Link: Clone + PartialEq + Serialize + for<'a> Deserialize<'a> {
    fn id(&self) -> Uuid;
    fn object(&self) -> (Uuid, Option<Uuid>);
    fn status(&self) -> &str;
    fn start(&self) -> DateTime<Utc>;
    fn end(&self) -> Option<DateTime<Utc>>;
    fn times(&mut self, start: DateTime<Utc>, end: Option<DateTime<Utc>>);
    fn disable(&mut self);
}
macro_rules! link {
    ($ty:ty,$object:ident,$dept:expr) => {
        impl Link for $ty {
            fn id(&self) -> Uuid {
                self.id
            }
            fn object(&self) -> (Uuid, Option<Uuid>) {
                (self.$object, ($dept)(self))
            }
            fn status(&self) -> &str {
                &self.status
            }
            fn start(&self) -> DateTime<Utc> {
                self.valid_from
            }
            fn end(&self) -> Option<DateTime<Utc>> {
                self.valid_until
            }
            fn times(&mut self, s: DateTime<Utc>, e: Option<DateTime<Utc>>) {
                self.valid_from = s;
                self.valid_until = e;
            }
            fn disable(&mut self) {
                self.status = "DISABLED".into();
            }
        }
    };
}
link!(Department, department_id, |_: &Department| None);
link!(PositionAssignment, position_id, |a: &PositionAssignment| a
    .department_id);
link!(Role, role_id, |_: &Role| None);

fn invalid(message: &str) -> PlanError {
    PlanError::Invalid(message.into())
}
fn v7(id: Uuid) -> bool {
    id.get_version_num() == 7 && id.get_variant() == uuid::Variant::RFC4122
}
fn micro(at: DateTime<Utc>) -> DateTime<Utc> {
    at.with_nanosecond((at.timestamp_subsec_nanos() / 1000) * 1000)
        .unwrap_or(at)
}
use chrono::Timelike;
fn finish<T: Link>(row: &mut T, now: DateTime<Utc>) {
    if row.start() < now {
        row.times(row.start(), Some(row.end().map_or(now, |end| end.min(now))));
    } else {
        row.disable();
    }
}
fn replace<T: Link>(old: &[T], items: &[Value], now: DateTime<Utc>) -> Result<Vec<T>, PlanError> {
    let mut wanted = BTreeMap::new();
    for raw in items {
        let mut row: T = serde_json::from_value(raw.clone())
            .map_err(|_| invalid("关联条目字段、必填项或类型不合法"))?;
        row.times(micro(row.start()), row.end().map(micro));
        if !v7(row.id())
            || !v7(row.object().0)
            || row.object().1.is_some_and(|id| !v7(id))
            || !matches!(row.status(), "ENABLED" | "DISABLED")
            || row.end().is_some_and(|e| e <= row.start())
        {
            return Err(invalid("关联标识、状态或有效期不合法"));
        }
        if wanted.insert(row.id(), row).is_some() {
            return Err(invalid("关联ID重复"));
        }
    }
    let mut result = Vec::new();
    for previous in old {
        if let Some(row) = wanted.remove(&previous.id()) {
            if previous.object() != row.object() {
                return Err(invalid("已有关系不能更换关联对象"));
            }
            if previous.end().is_some_and(|end| end <= now) && *previous != row {
                return Err(PlanError::Conflict("已结束历史不可改写".into()));
            }
            result.push(row);
        } else {
            let mut row = previous.clone();
            if row.end().is_none_or(|e| e > now) {
                finish(&mut row, now);
            }
            result.push(row);
        }
    }
    for row in wanted.into_values() {
        if row.end().is_some_and(|end| end <= now) {
            return Err(invalid("不能通过新关联补写已结束历史"));
        }
        result.push(row);
    }
    result.sort_by_key(Link::id);
    Ok(result)
}

fn coverage(
    departments: &[Department],
    dept: Uuid,
    start: DateTime<Utc>,
) -> Option<Option<DateTime<Utc>>> {
    let mut spans: Vec<_> = departments
        .iter()
        .filter(|d| d.department_id == dept && d.status == "ENABLED")
        .map(|d| (d.valid_from, d.valid_until))
        .collect();
    spans.sort_by_key(|s| s.0);
    let mut found = false;
    let mut end = Some(start);
    for (from, until) in spans {
        if !found {
            if from <= start && until.is_none_or(|u| u > start) {
                found = true;
                end = until;
            }
        } else if end.is_none() {
            break;
        } else if from <= end.unwrap_or(start) {
            end = match (end, until) {
                (Some(a), Some(b)) => Some(a.max(b)),
                _ => None,
            };
        } else {
            break;
        }
    }
    found.then_some(end)
}

/// Build an entire target, preserve ended history and compute department linkage.
/// Preview may fill acknowledgement IDs; save must supply the exact reviewed IDs.
pub fn prepare(
    before: &Snapshot,
    kind: Kind,
    mut request: Request,
    now: DateTime<Utc>,
    require_ack: bool,
) -> Result<Plan, PlanError> {
    request = canonical_request(kind, request)?;
    if request.items.len() > 128
        || !v7(request.operation_id)
        || request.expected_version.len() != 64
        || !request
            .expected_version
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        || request.reason.trim().is_empty()
        || request.reason.trim().chars().count() > 500
        || request.reason.chars().any(char::is_control)
    {
        return Err(invalid("请求数量、操作ID、版本或变更原因不合法"));
    }
    if (kind == Kind::Departments) != request.end_position_assignment_ids.is_some() {
        return Err(invalid(
            "部门请求须明确任职联动集合，其他类型不能携带该集合",
        ));
    }
    let now = micro(now);
    let mut after = before.clone();
    let mut affected = Vec::new();
    match kind {
        Kind::Departments => {
            after.departments = replace(&before.departments, &request.items, now)?;
            for a in &mut after.positions {
                if a.status != "ENABLED" || a.valid_until.is_some_and(|e| e <= now) {
                    continue;
                }
                if let Some(dept) = a.department_id {
                    let end = coverage(&after.departments, dept, a.valid_from.max(now));
                    match end {
                        Some(None) => {}
                        Some(Some(until)) if a.valid_until.is_some_and(|e| e <= until) => {}
                        Some(Some(until)) => {
                            a.valid_until = Some(until);
                            affected.push(a.id);
                        }
                        None => {
                            finish(a, now);
                            affected.push(a.id);
                        }
                    }
                }
            }
            affected.sort();
            let mut ack = request
                .end_position_assignment_ids
                .clone()
                .unwrap_or_default();
            ack.sort();
            if require_ack && ack != affected {
                return Err(PlanError::Conflict("任职联动集合与预览不一致".into()));
            }
            request.end_position_assignment_ids = Some(affected.clone());
            request.items = after
                .departments
                .iter()
                .filter(|r| r.valid_until.is_none_or(|e| e > now))
                .map(|r| serde_json::to_value(r).unwrap_or(Value::Null))
                .collect();
        }
        Kind::Positions => {
            after.positions = replace(&before.positions, &request.items, now)?;
            for a in after
                .positions
                .iter()
                .filter(|a| a.status == "ENABLED" && a.valid_until.is_none_or(|e| e > now))
            {
                if let Some(dept) = a.department_id {
                    if !coverage(&after.departments, dept, a.valid_from.max(now)).is_some_and(
                        |end| end.is_none() || a.valid_until.zip(end).is_some_and(|(a, b)| a <= b),
                    ) {
                        return Err(invalid(
                            "任职部门必须由该成员有效所属部门覆盖整个剩余任职有效期",
                        ));
                    }
                }
            }
            request.items = after
                .positions
                .iter()
                .filter(|r| r.valid_until.is_none_or(|e| e > now))
                .map(|r| serde_json::to_value(r).unwrap_or(Value::Null))
                .collect();
        }
        Kind::Roles => {
            after.roles = replace(&before.roles, &request.items, now)?;
            request.items = after
                .roles
                .iter()
                .filter(|r| r.valid_until.is_none_or(|e| e > now))
                .map(|r| serde_json::to_value(r).unwrap_or(Value::Null))
                .collect();
        }
    }
    unique(&after.departments, false)?;
    unique(&after.positions, false)?;
    unique(&after.roles, false)?;
    let primaries: Vec<_> = after
        .departments
        .iter()
        .filter(|d| d.is_primary)
        .cloned()
        .collect();
    unique(&primaries, true)?;
    request.preview_token = None;
    request.reason = request.reason.trim().into();
    Ok(Plan {
        after,
        affected_assignments: affected,
        request,
    })
}

fn unique<T: Link>(rows: &[T], primary: bool) -> Result<(), PlanError> {
    for (i, a) in rows
        .iter()
        .enumerate()
        .filter(|(_, r)| r.status() == "ENABLED")
    {
        for b in rows.iter().skip(i + 1).filter(|r| r.status() == "ENABLED") {
            if (primary || a.object() == b.object())
                && a.end().is_none_or(|e| b.start() < e)
                && b.end().is_none_or(|e| a.start() < e)
            {
                return Err(invalid("相同关联或主部门存在有效期重叠"));
            }
        }
    }
    Ok(())
}

/// Normalize independently of current state, allowing recovery after a save.
pub fn canonical_request(kind: Kind, mut request: Request) -> Result<Request, PlanError> {
    if request.reason.chars().any(char::is_control) {
        return Err(invalid("变更原因不能包含控制字符"));
    }
    fn rows<T: Link>(items: Vec<Value>) -> Result<Vec<Value>, PlanError> {
        let mut out = BTreeMap::new();
        for raw in items {
            let mut row: T = serde_json::from_value(raw)
                .map_err(|_| invalid("关联条目字段、必填项或类型不合法"))?;
            row.times(micro(row.start()), row.end().map(micro));
            if out
                .insert(
                    row.id(),
                    serde_json::to_value(row).map_err(|_| invalid("条目无法规范化"))?,
                )
                .is_some()
            {
                return Err(invalid("关联ID重复"));
            }
        }
        Ok(out.into_values().collect())
    }
    request.items = match kind {
        Kind::Departments => rows::<Department>(request.items)?,
        Kind::Positions => rows::<PositionAssignment>(request.items)?,
        Kind::Roles => rows::<Role>(request.items)?,
    };
    if let Some(ids) = request.end_position_assignment_ids.as_mut() {
        ids.sort();
        if ids.windows(2).any(|p| p[0] == p[1]) {
            return Err(invalid("任职联动ID重复"));
        }
    }
    request.reason = request.reason.trim().into();
    request.preview_token = None;
    Ok(request)
}

/// Sweep half-open future intervals, grouping equal-time starts and endings.
pub fn check_capacity(
    intervals: &[(DateTime<Utc>, Option<DateTime<Utc>>)],
    now: DateTime<Utc>,
) -> Result<(), PlanError> {
    let mut events = BTreeMap::<_, i32>::new();
    for (start, end) in intervals {
        if end.is_some_and(|e| e <= now) {
            continue;
        }
        *events.entry((*start).max(now)).or_default() += 1;
        if let Some(end) = end {
            *events.entry(*end).or_default() -= 1;
        }
    }
    let mut count = 0;
    for delta in events.values() {
        count += delta;
        if count > 8 {
            return Err(invalid(
                "每个组织成员的有效关联在当前或未来任一时刻不能超过8条",
            ));
        }
    }
    Ok(())
}

/// Reject duplicate JSON fields recursively, before converting to typed requests.
pub struct StrictValue(pub Value);
impl<'de> Deserialize<'de> for StrictValue {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Value;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("strict JSON")
            }
            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                mut map: M,
            ) -> Result<Value, M::Error> {
                let mut out = serde_json::Map::new();
                while let Some(k) = map.next_key::<String>()? {
                    if out.contains_key(&k) {
                        return Err(serde::de::Error::custom("重复JSON字段"));
                    }
                    out.insert(k, map.next_value::<StrictValue>()?.0);
                }
                Ok(Value::Object(out))
            }
            fn visit_seq<S: serde::de::SeqAccess<'de>>(
                self,
                mut seq: S,
            ) -> Result<Value, S::Error> {
                let mut out = Vec::new();
                while let Some(v) = seq.next_element::<StrictValue>()? {
                    out.push(v.0);
                }
                Ok(Value::Array(out))
            }
            fn visit_str<E: serde::de::Error>(self, s: &str) -> Result<Value, E> {
                Ok(Value::String(s.into()))
            }
            fn visit_string<E: serde::de::Error>(self, s: String) -> Result<Value, E> {
                Ok(Value::String(s))
            }
            fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Value, E> {
                Ok(Value::Bool(v))
            }
            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Value, E> {
                Ok(v.into())
            }
            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Value, E> {
                Ok(v.into())
            }
            fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Value, E> {
                serde_json::Number::from_f64(v)
                    .map(Value::Number)
                    .ok_or_else(|| E::custom("非法数值"))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Value, E> {
                Ok(Value::Null)
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Value, E> {
                Ok(Value::Null)
            }
        }
        d.deserialize_any(Visitor).map(Self)
    }
}

fn expanded<T: Link>(before: &[T], after: &[T]) -> Vec<Uuid> {
    after
        .iter()
        .filter(|r| {
            r.status() == "ENABLED"
                && !before.iter().any(|old| {
                    old.id() == r.id()
                        && old.object() == r.object()
                        && old.status() == "ENABLED"
                        && r.start() >= old.start()
                        && (old.end().is_none()
                            || r.end().zip(old.end()).is_some_and(|(a, b)| a <= b))
                })
        })
        .map(Link::id)
        .collect()
}
/// Department association IDs whose enabled interval expands.
pub fn expanded_departments(before: &Snapshot, after: &Snapshot) -> Vec<Uuid> {
    expanded(&before.departments, &after.departments)
}
/// Position assignment IDs whose enabled interval expands.
pub fn expanded_positions(before: &Snapshot, after: &Snapshot) -> Vec<Uuid> {
    expanded(&before.positions, &after.positions)
}
/// Role association IDs whose enabled interval expands.
pub fn expanded_role_links(before: &Snapshot, after: &Snapshot) -> Vec<Uuid> {
    expanded(&before.roles, &after.roles)
}
/// Role IDs newly added, re-enabled or extended, including existing association IDs.
pub fn expanded_roles(before: &Snapshot, after: &Snapshot) -> Vec<Uuid> {
    let ids = expanded_role_links(before, after);
    after
        .roles
        .iter()
        .filter(|r| ids.contains(&r.id))
        .map(|r| r.role_id)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect()
}
