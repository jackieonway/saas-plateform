//! Candidate-only complete-set management. Runtime authorization remains unchanged.
mod authority;
mod routes;
mod store;
use crate::{
    error::AppError,
    extractors::CurrentUser,
    state::AppState,
    util::{audit, hash},
};
use chrono::Utc;
use rand::RngCore;
pub(crate) use routes::routes;
use saas_platform_backend::membership_relations::{
    self as relations,
    plan::{self, Kind, PlanError, Request},
    Snapshot,
};
use serde_json::{json, Value};
use sqlx::{Postgres, Transaction};
use std::collections::HashSet;
use uuid::Uuid;

fn plan_error(error: PlanError) -> AppError {
    match error {
        PlanError::Invalid(s) => AppError::bad_request(s),
        PlanError::Conflict(s) => AppError::conflict(s),
    }
}
fn storage_error(error: relations::StoreError) -> AppError {
    match error {
        relations::StoreError::NotFound => AppError::not_found("有效员工成员不存在"),
        relations::StoreError::Conflict => AppError::conflict("成员身份或关联版本已变化"),
        relations::StoreError::Database(e) => database_error(e),
    }
}
pub(crate) fn database_error(e: sqlx::Error) -> AppError {
    match e.as_database_error().and_then(|e| e.code()).as_deref() {
        Some("23514" | "23P01" | "23503") => {
            AppError::bad_request("关联违反归属、有效期、重复或各8条限制")
        }
        Some("23505" | "40001" | "40P01") => {
            AppError::conflict("关联或操作记录发生并发冲突，请重读")
        }
        _ => e.into(),
    }
}
fn sized(v: Value) -> Result<Value, AppError> {
    if v.to_string().len() > 1024 * 1024 {
        Err(AppError::bad_request("关联响应超过1MiB限额"))
    } else {
        Ok(v)
    }
}
fn parse_request(raw: Value) -> Result<Request, AppError> {
    serde_json::from_value(raw)
        .map_err(|_| AppError::bad_request("完整关联请求缺少必填集合或包含未知字段"))
}

type Context = (
    store::Member,
    relations::LockedMember,
    Snapshot,
    Value,
    crate::authorization::FreshEmployee,
    Value,
);
async fn context(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
    id: Uuid,
    kind: Kind,
    writing: bool,
    visibility: store::TargetVisibility<'_>,
) -> Result<Context, AppError> {
    let target = store::locate(tx, id, visibility).await?;
    let proof = crate::authorization::require_employee_context_in_tx(tx, actor).await?;
    store::locks(
        tx,
        actor.user_id,
        proof.membership_id,
        &target,
        actor.session_id,
    )
    .await?;
    let target = store::locate(tx, id, visibility).await?;
    let (proof, auth) =
        authority::check(state, tx, actor, &target, kind, writing, visibility).await?;

    let lock = relations::lock_member(tx, target.target, target.identity, target.revision)
        .await
        .map_err(storage_error)?;
    let snapshot = lock.snapshot(tx).await.map_err(storage_error)?;
    let catalog = store::catalog(tx, &target).await?;
    Ok((target, lock, snapshot, catalog, proof, auth))
}
fn output(
    target: &store::Member,
    before: &Snapshot,
    catalog: &Value,
    auth: &Value,
    kind: Kind,
) -> Value {
    let items = match kind {
        Kind::Departments => json!(before.departments),
        Kind::Positions => json!(before.positions),
        Kind::Roles => json!(before.roles),
    };
    let can_manage = kind != Kind::Positions
        || auth["menus"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|r| r["permission"] == "system:user:write"));
    json!({"target":target.target,"version":store::version(before,catalog,auth,Utc::now()),"items":items,"capabilities":capabilities(),"limits":{"maxActive":8,"maxRequestItems":128},"canManage":can_manage,"readOnlyReason":if can_manage { Value::Null } else { json!("缺少system:user:write") }})
}
fn capabilities() -> Value {
    json!({"completeSet":true,"previewRequired":true,"scheduledIntervals":true,
        "departmentLinkedEndings":true,"runtimeActivated":true})
}
/// 成员关联、个人限制及授权说明共享的员工目标读取门禁。
///
/// 返回的谓词直接内嵌进各入口的 SELECT，与成员列表/详情两个主查询一致；
/// 不再单独做一次 EXISTS，避免同一请求内出现两次可见性判定。
async fn employee_read_proof(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
) -> Result<(String, crate::permission_evaluation::Evaluation), AppError> {
    let _ = state;
    let proof = crate::permission_evaluation::load_system_in_tx(tx, actor).await?;
    let filter =
        crate::permission_evaluation::member_visibility_sql(&proof, "m", "o", true, false)?;
    Ok((filter, proof))
}

/// 需要“仅确认目标仍可见”的场景（写事务提交前复核）使用；
/// 读入口请直接把谓词交给 SQL，不要再走这里。
async fn employee_visible_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    visibility: store::TargetVisibility<'_>,
) -> Result<(), AppError> {
    let visible: bool = sqlx::query_scalar(&store::visible_sql(visibility.filter))
        .bind(id)
        .bind(visibility.scope)
        .fetch_one(&mut **tx)
        .await?;
    if !visible {
        return Err(AppError::not_found("有效员工成员不存在"));
    }
    Ok(())
}

/// 写事务中重算并绑定原授权版本，避免提交前撤权或目标离开范围后泄露响应。
async fn confirm_employee_read_in_tx(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
    id: Uuid,
    proof: &crate::permission_evaluation::Evaluation,
    visibility: store::TargetVisibility<'_>,
) -> Result<(), AppError> {
    let (filter, current) = employee_read_proof(state, tx, actor).await?;
    if current.version() != proof.version() || Utc::now() >= proof.expires_at() {
        return Err(AppError::conflict(
            "员工数据读取授权已变化，请重新读取后重试",
        ));
    }
    // 授权版本未变，但提交前仍须按同一组约束确认目标没有被移出管理范围。
    employee_visible_in_tx(
        tx,
        id,
        store::TargetVisibility {
            filter: &filter,
            scope: visibility.scope,
        },
    )
    .await
}

pub(super) async fn read(
    state: &AppState,
    actor: &CurrentUser,
    id: Uuid,
    kind: Kind,
) -> Result<Value, AppError> {
    authority::gate(state)?;
    let mut tx = store::begin(&state.pool).await?;
    // 成员关联详情也是员工数据读取入口，不能仅以管理子树放行。
    // 可见性谓词与管理组织范围都进 SQL，与成员列表/详情主查询同一口径。
    let scope = state.scoped_org_ids(actor).await?;
    let (filter, read_proof) = employee_read_proof(state, &mut tx, actor).await?;
    let visibility = store::TargetVisibility {
        filter: &filter,
        scope: scope.as_ref(),
    };
    let (target, _, snapshot, catalog, _, auth) =
        context(state, &mut tx, actor, id, kind, false, visibility).await?;
    let result = sized(output(&target, &snapshot, &catalog, &auth, kind))?;
    let (_, fresh) =
        authority::check(state, &mut tx, actor, &target, kind, false, visibility).await?;
    if fresh != auth {
        return Err(AppError::conflict("读取期间管理边界已变化"));
    }
    tx.commit().await?;
    crate::permission_evaluation::revalidate(state, &read_proof).await?;
    Ok(result)
}

fn eligible(catalog: &Value, name: &str) -> HashSet<Uuid> {
    catalog[name]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["eligible"] == true)
        .filter_map(|r| r["id"].as_str()?.parse().ok())
        .collect()
}
fn validate_catalog(
    before: &Snapshot,
    after: &Snapshot,
    catalog: &Value,
    now: chrono::DateTime<Utc>,
) -> Result<(), AppError> {
    let d = eligible(catalog, "departments");
    let p = eligible(catalog, "positions");
    let r = eligible(catalog, "roles");
    let expanded_d = plan::expanded_departments(before, after);
    let expanded_p = plan::expanded_positions(before, after);
    let expanded_r = plan::expanded_role_links(before, after);
    for row in &after.departments {
        if !catalog["departments"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|r| r["id"] == json!(row.department_id)))
        {
            return Err(AppError::bad_request("所属部门不在目标组织目录内"));
        }
        if expanded_d.contains(&row.id) && !d.contains(&row.department_id) {
            return Err(AppError::bad_request("所属部门不在本组织有效目录内"));
        }
    }
    for row in &after.positions {
        if !catalog["positions"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|r| r["id"] == json!(row.position_id)))
            || row.department_id.is_some_and(|id| {
                !catalog["departments"]
                    .as_array()
                    .is_some_and(|rows| rows.iter().any(|r| r["id"] == json!(id)))
            })
        {
            return Err(AppError::bad_request("岗位或任职部门不在目标组织目录内"));
        }
        if expanded_p.contains(&row.id)
            && (!p.contains(&row.position_id)
                || row.department_id.is_some_and(|id| !d.contains(&id)))
        {
            return Err(AppError::bad_request("岗位或任职部门不在本组织有效目录内"));
        }
    }
    for row in &after.roles {
        if !catalog["roles"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|r| r["id"] == json!(row.role_id)))
        {
            return Err(AppError::bad_request("角色不在同租户祖先目录内"));
        }
        if expanded_r.contains(&row.id) && !r.contains(&row.role_id) {
            return Err(AppError::bad_request("角色不在同租户有效祖先目录内"));
        }
    }
    let di: Vec<_> = after
        .departments
        .iter()
        .filter(|a| a.status == "ENABLED" && d.contains(&a.department_id))
        .map(|a| (a.valid_from, a.valid_until))
        .collect();
    let pi: Vec<_> = after
        .positions
        .iter()
        .filter(|a| {
            a.status == "ENABLED"
                && p.contains(&a.position_id)
                && a.department_id.is_none_or(|id| d.contains(&id))
        })
        .map(|a| (a.valid_from, a.valid_until))
        .collect();
    let ri: Vec<_> = after
        .roles
        .iter()
        .filter(|a| a.status == "ENABLED" && r.contains(&a.role_id))
        .map(|a| (a.valid_from, a.valid_until))
        .collect();
    for intervals in [&di, &pi, &ri] {
        plan::check_capacity(intervals, now).map_err(plan_error)?;
    }
    Ok(())
}
pub(super) async fn change(
    state: &AppState,
    actor: &CurrentUser,
    id: Uuid,
    kind: Kind,
    raw: Value,
    preview: bool,
    headers: &axum::http::HeaderMap,
) -> Result<Value, AppError> {
    authority::gate(state)?;
    let request = parse_request(raw)?;
    let credential = request.preview_token.clone();
    let canonical = plan::canonical_request(kind, request.clone()).map_err(plan_error)?;
    let digest = hash::sha256_hex(&serde_json::to_string(&canonical).map_err(anyhow::Error::from)?);
    let mut tx = store::begin(&state.pool).await?;
    let scope = state.scoped_org_ids(actor).await?;
    let (filter, read_proof) = employee_read_proof(state, &mut tx, actor).await?;
    let visibility = store::TargetVisibility {
        filter: &filter,
        scope: scope.as_ref(),
    };
    let (target, mut lock, before, catalog, proof, auth) =
        context(state, &mut tx, actor, id, kind, true, visibility).await?;
    if !preview {
        if let Some((member, session, target_id, old_kind, old_digest, result)) =
            store::operation(&mut tx, request.operation_id).await?
        {
            if member != proof.membership_id
                || session != actor.session_id
                || target_id != id
                || old_kind != kind.as_str()
                || old_digest != digest
            {
                return Err(AppError::conflict("operationId已绑定其他意图或身份"));
            }
            confirm_employee_read_in_tx(state, &mut tx, actor, id, &read_proof, visibility).await?;
            tx.commit().await?;
            return Ok(result);
        }
    }
    let version = store::version(&before, &catalog, &auth, Utc::now());
    if request.expected_version != version {
        return Err(AppError::conflict("关联、目录、身份或管理边界版本已变化"));
    }
    let plan = plan::prepare(&before, kind, request, Utc::now(), !preview).map_err(plan_error)?;
    validate_catalog(&before, &plan.after, &catalog, Utc::now())?;
    authority::delegation(&mut tx, actor, &target, &before, &plan, kind).await?;
    let canonical = plan.request;
    let digest = hash::sha256_hex(&serde_json::to_string(&canonical).map_err(anyhow::Error::from)?);
    if preview {
        let mut bytes = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut bytes);
        let token = hex::encode(bytes);
        let token_hash = hash::sha256_hex(&token);
        let binding = store::PreviewBinding {
            token: &token_hash,
            operation: canonical.operation_id,
            actor_member: proof.membership_id,
            session: actor.session_id,
            identity: proof.identity_version,
            account: proof.account_version,
            target: id,
            kind: kind.as_str(),
            digest: &digest,
            version: &version,
        };
        store::preview(&mut tx, &binding).await?;
        let mut normalized = serde_json::to_value(&canonical).map_err(anyhow::Error::from)?;
        normalized["previewToken"] = json!(token);
        let result = sized(
            json!({"target":target.target,"kind":kind,"version":version,"before":before,"after":plan.after,"endPositionAssignmentIds":plan.affected_assignments,"request":normalized,"previewToken":token,"expiresAt":Utc::now()+chrono::Duration::minutes(3),"compatibility":{"runtimeActivated":true,"consumerProjection":"REVALIDATED_AT_READ"}}),
        )?;
        let (_, fresh) =
            authority::check(state, &mut tx, actor, &target, kind, true, visibility).await?;
        if fresh != auth {
            return Err(AppError::conflict("预览期间管理权限已变化"));
        }
        confirm_employee_read_in_tx(state, &mut tx, actor, id, &read_proof, visibility).await?;
        tx.commit().await?;
        return Ok(result);
    }
    let token = credential
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| AppError::bad_request("保存必须提交相同目标的previewToken"))?;
    let token_hash = hash::sha256_hex(&token);
    let binding = store::PreviewBinding {
        token: &token_hash,
        operation: canonical.operation_id,
        actor_member: proof.membership_id,
        session: actor.session_id,
        identity: proof.identity_version,
        account: proof.account_version,
        target: id,
        kind: kind.as_str(),
        digest: &digest,
        version: &version,
    };
    store::check_preview(&mut tx, &binding).await?;
    lock.apply(&mut tx, &before, &plan.after)
        .await
        .map_err(storage_error)?;
    store::capacity(&mut tx, id).await?;
    let after = lock.snapshot(&mut tx).await.map_err(storage_error)?;
    let (_, fresh) =
        authority::check(state, &mut tx, actor, &target, kind, true, visibility).await?;
    if fresh != auth {
        return Err(AppError::conflict("保存期间管理边界已变化"));
    }
    let detail=json!({"operationId":canonical.operation_id,"membershipId":id,"kind":kind,"beforeRevision":before.version,"afterRevision":after.version,"endedAssignments":plan.affected_assignments,"reason":canonical.reason}).to_string();
    audit::write_in_tx(
        &mut tx,
        audit::AuditInfo {
            user_id: Some(actor.user_id),
            username: &actor.username,
            tenant_id: Some(actor.tenant_id),
            organization_id: Some(actor.org_id),
            action: "MEMBERSHIP_RELATION_CHANGE",
            detail: &detail,
            ip: &audit::client_ip(headers),
            user_agent: &audit::ua_of(headers),
        },
    )
    .await?;
    let mut result = output(&target, &after, &catalog, &auth, kind);
    result["operationId"] = json!(canonical.operation_id);
    result["auditId"] = json!(store::audit_id(&mut tx, actor.user_id, &detail).await?);
    let result = sized(result)?;
    store::save_operation(&mut tx, &binding, &result).await?;
    let (_, fresh) =
        authority::check(state, &mut tx, actor, &target, kind, true, visibility).await?;
    if fresh != auth {
        return Err(AppError::conflict("提交前管理权限已变化"));
    }
    confirm_employee_read_in_tx(state, &mut tx, actor, id, &read_proof, visibility).await?;
    tx.commit().await.map_err(database_error)?;
    Ok(result)
}

pub(super) async fn options(
    state: &AppState,
    actor: &CurrentUser,
    target: relations::Target,
    kind: Kind,
) -> Result<Value, AppError> {
    authority::gate(state)?;
    let mut tx = store::begin(&state.pool).await?;
    let scope = state.scoped_org_ids(actor).await?;
    let (filter, read_proof) = employee_read_proof(state, &mut tx, actor).await?;
    let visibility = store::TargetVisibility {
        filter: &filter,
        scope: scope.as_ref(),
    };
    let (member, _, before, catalog, proof, auth) = context(
        state,
        &mut tx,
        actor,
        target.membership_id,
        kind,
        true,
        visibility,
    )
    .await?;
    if member.target != target {
        return Err(AppError::not_found("目标成员与租户组织不一致"));
    }
    let key = match kind {
        Kind::Departments => "departments",
        Kind::Positions => "positions",
        Kind::Roles => "roles",
    };
    let mut records = Vec::new();
    for row in catalog[key]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["eligible"] == true)
    {
        if kind == Kind::Roles {
            let id: Uuid = row["id"]
                .as_str()
                .and_then(|s| s.parse().ok())
                .ok_or(AppError::Unavailable)?;
            match crate::membership_lifecycle::access::require_role_assignment_in_tx(
                &mut tx,
                actor,
                member.user_id,
                &[id],
            )
            .await
            {
                Ok(()) => {}
                Err(AppError::Forbidden(_) | AppError::OperationDenied) => continue,
                Err(error) => return Err(error),
            }
        }
        let mut record = json!({"id":row["id"],"name":row["name"],"status":row["status"]});
        if kind == Kind::Departments {
            record["parentId"] = row["parentId"].clone();
            let mut path = vec![json!({"id":row["id"],"name":row["name"]})];
            let mut parent = row["parentId"].clone();
            let departments = catalog["departments"]
                .as_array()
                .ok_or(AppError::Unavailable)?;
            while !parent.is_null() {
                let item = departments
                    .iter()
                    .find(|r| r["id"] == parent)
                    .ok_or(AppError::Unavailable)?;
                if path.len() >= departments.len() {
                    return Err(AppError::Unavailable);
                }
                path.push(json!({"id":item["id"],"name":item["name"]}));
                parent = item["parentId"].clone();
            }
            path.reverse();
            record["path"] = json!(path);
        }
        records.push(record);
    }
    let (_, fresh) =
        authority::check(state, &mut tx, actor, &member, kind, true, visibility).await?;
    if fresh != auth {
        return Err(AppError::conflict("目录读取期间权限已变化"));
    }
    let _ = proof;
    let result = sized(
        json!({"target":target,"version":store::version(&before,&catalog,&auth,Utc::now()),"records":records,"capabilities":capabilities(),"limits":{"maxActive":8,"maxRequestItems":128},"canManage":true,"readOnlyReason":null}),
    )?;
    tx.commit().await?;
    crate::permission_evaluation::revalidate(state, &read_proof).await?;
    Ok(result)
}
pub(super) async fn result(
    state: &AppState,
    actor: &CurrentUser,
    id: Uuid,
) -> Result<Value, AppError> {
    authority::gate(state)?;
    let mut tx = store::begin(&state.pool).await?;
    let (member, session, target, kind, _, result) = store::operation(&mut tx, id)
        .await?
        .ok_or_else(|| AppError::not_found("原操作结果不存在"))?;
    let owner = crate::authorization::require_employee_context_in_tx(&mut tx, actor).await?;
    if member != owner.membership_id || session != actor.session_id {
        return Err(AppError::not_found("原操作结果不属于当前身份"));
    }
    let scope = state.scoped_org_ids(actor).await?;
    let (filter, read_proof) = employee_read_proof(state, &mut tx, actor).await?;
    let visibility = store::TargetVisibility {
        filter: &filter,
        scope: scope.as_ref(),
    };
    let kind = serde_json::from_value::<Kind>(json!(kind)).map_err(|_| AppError::Unavailable)?;
    let (_, _, _, _, proof, _) =
        context(state, &mut tx, actor, target, kind, true, visibility).await?;
    if member != proof.membership_id || session != actor.session_id {
        return Err(AppError::not_found("原操作结果不属于当前身份"));
    }
    tx.commit().await?;
    crate::permission_evaluation::revalidate(state, &read_proof).await?;
    Ok(result)
}

#[cfg(test)]
pub(crate) mod tests;
