//! Structural preview combines the authoritative evaluator with management gates.
mod model;
mod presentation;
mod storage;

use super::{relations, sized, storage_error, store};
use crate::{
    authorization::{self, FreshEmployee},
    error::AppError,
    extractors::{ApiJson, CurrentUser},
    state::AppState,
    util::{audit, hash, uuid7},
};
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    routing::{get, post},
    Json, Router,
};
use model::{Configuration, Request};
use rand::RngCore;
use saas_platform_backend::membership_relations::{plan::StrictValue, Target};
use serde_json::{json, Value};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

pub(super) const KIND: &str = "customizations";
const READ: &str = "system:member-customization:read";
const WRITE: &str = "system:member-customization:write";

/// Preview and commit evaluate the same immutable target sources in the caller's
/// ordered transaction; candidate restrictions are applied in memory only.
async fn review(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
    target: Target,
    before: &Configuration,
    after: &Configuration,
) -> Result<Value, AppError> {
    use crate::permission_evaluation::{self as evaluation, Principal};
    let binding = evaluation::binding_in_tx(tx, actor).await?;
    // Dormant restrictions also constrain future sources. Their removal must
    // not evade delegation simply because no current row is readable.
    let structural = model::plan(before, after.clone());
    if binding.member == target.membership_id && structural.may_expand {
        return Err(AppError::forbidden("不能为自己解除持续生效的限制"));
    }
    let caps =
        serde_json::to_value(&state.config.data_grant_policy).map_err(|_| AppError::Unavailable)?;
    let applications:Vec<Uuid>=sqlx::query_scalar("SELECT id FROM applications WHERE id IN (SELECT application_id FROM organization_applications WHERE organization_id=$1) OR id IN(SELECT application_id FROM membership_function_exclusions WHERE membership_id=$2) OR id IN(SELECT application_id FROM membership_data_restrictions WHERE membership_id=$2) ORDER BY id")
        .bind(target.organization_id).bind(target.membership_id).fetch_all(&mut **tx).await?;
    if applications.len() > 64 {
        return Err(AppError::Unavailable);
    }
    let old = Some(serde_json::to_value(before).map_err(|_| AppError::Unavailable)?);
    let new = Some(serde_json::to_value(after).map_err(|_| AppError::Unavailable)?);
    let mut before_results = Vec::new();
    let mut after_results = Vec::new();
    let mut expires = binding.credential_expires;
    for app in applications {
        let previous = evaluation::load_subject_in_tx(
            tx,
            target,
            app,
            &caps,
            &old,
            binding.credential_expires,
        )
        .await?;
        let next = evaluation::load_subject_in_tx(
            tx,
            target,
            app,
            &caps,
            &new,
            binding.credential_expires,
        )
        .await?;
        let actor_result =
            evaluation::load_in_tx(tx, Principal::Employee(binding), app, &caps).await?;
        for restored in before
            .function_exclusions
            .iter()
            .filter(|f| f.application_id == app && !after.function_exclusions.contains(f))
        {
            let code: String = sqlx::query_scalar(
                "SELECT code FROM application_permissions WHERE id=$1 AND application_id=$2",
            )
            .bind(restored.permission_id)
            .bind(app)
            .fetch_one(&mut **tx)
            .await?;
            if !actor_result.allowed_functions().contains(&code) {
                return Err(AppError::forbidden("恢复休眠功能也须具备可委派功能"));
            }
        }
        let gained = next
            .allowed_functions()
            .difference(&previous.allowed_functions())
            .cloned()
            .collect::<Vec<_>>();
        if gained
            .iter()
            .any(|f| !actor_result.allowed_functions().contains(f))
        {
            return Err(AppError::forbidden("恢复后的功能超出操作者可委派权限"));
        }
        if binding.member == target.membership_id
            && (!gained.is_empty() || !next.is_data_subset_of(&previous))
        {
            return Err(AppError::forbidden("不能为自己解除限制以扩大最终授权"));
        }
        let relaxes_persistent_data =
            structural.changes["data"]
                .as_array()
                .is_some_and(|changes| {
                    changes
                        .iter()
                        .any(|c| c["applicationId"] == json!(app) && c["mayExpand"] == true)
                });
        if relaxes_persistent_data || !next.is_data_subset_of(&previous) {
            let is_super_admin: bool =
                sqlx::query_scalar("SELECT is_super_admin FROM users WHERE id=$1")
                    .bind(actor.user_id)
                    .fetch_one(&mut **tx)
                    .await?;
            let platform_super_admin = is_super_admin
                && crate::membership_lifecycle::access::is_actual_platform_root_in_tx(tx, actor)
                    .await?;
            if !platform_super_admin {
                let orgs:Vec<Uuid>=sqlx::query_scalar("WITH RECURSIVE roots AS (SELECT id,parent_id,tenant_id FROM organizations WHERE id=$1 UNION SELECT o.id,o.parent_id,o.tenant_id FROM organizations o JOIN roots r ON o.parent_id=r.id AND o.tenant_id=r.tenant_id) SELECT id FROM roots")
                    .bind(target.organization_id).fetch_all(&mut **tx).await?;
                for org in orgs {
                    let ancestors:Vec<Uuid>=sqlx::query_scalar("WITH RECURSIVE chain AS (SELECT id,parent_id FROM organizations WHERE id=$1 UNION SELECT o.id,o.parent_id FROM organizations o JOIN chain c ON o.id=c.parent_id) SELECT id FROM chain").bind(org).fetch_all(&mut **tx).await?;
                    if !state
                        .config
                        .data_grant_policy
                        .management_scopes
                        .iter()
                        .any(|s| {
                            s.write
                                && s.tenant_id == target.tenant_id
                                && (s.organization_id == org
                                    || (s.include_descendants
                                        && ancestors.contains(&s.organization_id)))
                        })
                    {
                        return Err(AppError::forbidden("恢复后的数据范围超出显式委派范围"));
                    }
                }
            }
        }
        let native: bool = sqlx::query_scalar("SELECT code='system' FROM applications WHERE id=$1")
            .bind(app)
            .fetch_one(&mut **tx)
            .await?;
        if !native {
            next.resource_grants(chrono::Utc::now())?;
        }
        expires = expires
            .min(previous.expires_at())
            .min(next.expires_at())
            .min(actor_result.expires_at());
        before_results.push(previous.explanation()?);
        after_results.push(next.explanation()?);
    }
    Ok(
        json!({"status":"AVAILABLE","before":before_results,"after":after_results,"expiresAt":expires}),
    )
}

struct Context {
    member: store::Member,
    proof: FreshEmployee,
    authority: Value,
    can_manage: bool,
}

async fn context(
    state: &AppState,
    actor: &CurrentUser,
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    write: bool,
) -> Result<Context, AppError> {
    super::authority::gate(state)?;
    let target = store::locate(tx, id).await?;
    let proof = authorization::require_employee_context_in_tx(tx, actor).await?;
    store::locks(
        tx,
        actor.user_id,
        proof.membership_id,
        &target,
        actor.session_id,
    )
    .await?;
    let member = store::locate(tx, id).await?;
    if target.target != member.target
        || target.identity != member.identity
        || target.user_id != member.user_id
    {
        return Err(AppError::conflict("成员身份已变化"));
    }
    let org = member.target.organization_id;
    let mut auth = crate::data_policies::authorize(state, tx, actor, org, READ, false).await?;
    let can_manage = match crate::data_policies::authorize(state, tx, actor, org, WRITE, true).await
    {
        Ok(_) => true,
        Err(AppError::Forbidden(_)) if !write => false,
        Err(error) => return Err(error),
    };
    let account: i64 = sqlx::query_scalar("SELECT session_version FROM users WHERE id=$1")
        .bind(member.user_id)
        .fetch_one(&mut **tx)
        .await?;
    auth["targetIdentity"] = json!(member.identity);
    auth["targetAccount"] = json!(account);
    auth["actorSession"] = json!(actor.session_id);
    auth["target"] = json!(member.target);
    let fresh = authorization::require_employee_context_in_tx(tx, actor).await?;
    if fresh != proof {
        return Err(AppError::conflict("操作者身份已变化"));
    }
    Ok(Context {
        member,
        proof,
        authority: auth,
        can_manage,
    })
}

async fn snapshot(tx: &mut Transaction<'_, Postgres>, ctx: &Context) -> Result<Value, AppError> {
    let target = ctx.member.target;
    let lock = relations::lock_member(tx, target, ctx.member.identity, ctx.member.revision)
        .await
        .map_err(storage_error)?;
    let member = lock.snapshot(tx).await.map_err(storage_error)?;
    let relation_catalog = store::catalog(tx, &ctx.member).await?;
    let relation_version = store::version(
        &member,
        &relation_catalog,
        &ctx.authority,
        chrono::Utc::now(),
    );
    let policies = crate::data_policies::store::snapshot(tx, target.organization_id).await?;
    let id = target.membership_id;
    let (rev, config) = storage::load(tx, id).await?;
    let sources = storage::source_status(tx, id, &config).await?;
    let presentation = presentation::load(tx, target).await?;
    let catalog:Value=sqlx::query_scalar(r#"
      WITH RECURSIVE chain AS (
        SELECT id,parent_id FROM organizations WHERE id=$1 UNION SELECT o.id,o.parent_id FROM organizations o JOIN chain c ON o.id=c.parent_id
      ), apps AS (SELECT DISTINCT application_id FROM organization_applications WHERE organization_id IN (SELECT id FROM chain))
      SELECT jsonb_build_array(
        (SELECT jsonb_agg(to_jsonb(p) ORDER BY p.id) FROM application_permissions p WHERE p.application_id IN (SELECT application_id FROM apps)),
        (SELECT jsonb_agg(to_jsonb(d) ORDER BY d.permission_id,d.required_permission_id) FROM application_permission_dependencies d WHERE d.application_id IN (SELECT application_id FROM apps)),
        (SELECT jsonb_agg(to_jsonb(m) ORDER BY m.id) FROM menus m WHERE m.id IN (SELECT rm.menu_id FROM role_menus rm JOIN membership_roles r ON r.role_id=rm.role_id WHERE r.membership_id=$2)),
        (SELECT jsonb_agg(to_jsonb(a) ORDER BY a.organization_id,a.application_id) FROM organization_applications a WHERE a.organization_id IN (SELECT id FROM chain)),
        (SELECT jsonb_agg(to_jsonb(m) ORDER BY m.organization_id,m.menu_id) FROM organization_menus m WHERE m.organization_id IN (SELECT id FROM chain)),
        (SELECT jsonb_agg(to_jsonb(a) ORDER BY a.application_id) FROM tenant_applications a WHERE a.tenant_id=$3),
        (SELECT jsonb_agg(to_jsonb(m) ORDER BY m.menu_id) FROM tenant_menus m WHERE m.tenant_id=$3))
    "#).bind(target.organization_id).bind(id).bind(target.tenant_id).fetch_one(&mut **tx).await?;
    let version = hash::sha256_hex(
        &json!([
            "customizations-v1",
            relation_version,
            policies,
            catalog,
            rev,
            config,
            sources,
            presentation
        ])
        .to_string(),
    );
    sized(
        json!({"target":target,"version":version,"revision":rev,"configuration":config,"sourceStatus":sources,"catalog":presentation,"canManage":ctx.can_manage,"readOnlyReason":if ctx.can_manage{Value::Null}else{json!("缺少写入功能、平台根身份或显式写范围")},"capabilities":{"structuralPreview":true,"effectiveImpact":true,"onlineWrite":true},"limits":{"functionExclusions":128,"dataRestrictions":128}}),
    )
}

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/memberships/{id}/customizations", get(read).put(save))
        .route(
            "/api/memberships/{id}/customizations/preview",
            post(preview),
        )
        .route(
            "/api/memberships/{id}/effective-authorization",
            get(effective),
        )
}
async fn effective(
    State(state): State<AppState>,
    actor: CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, AppError> {
    super::authority::gate(&state)?;
    let mut tx = store::begin(&state.pool).await?;
    let target = store::locate(&mut tx, uuid7::parse_uuid(&id)?).await?;
    let auth = crate::data_policies::authorize(
        &state,
        &mut tx,
        &actor,
        target.target.organization_id,
        "system:effective-authorization:read",
        false,
    )
    .await?;
    let binding = crate::permission_evaluation::binding_in_tx(&mut tx, &actor).await?;
    let apps:Vec<Uuid>=sqlx::query_scalar("SELECT application_id FROM organization_applications WHERE organization_id=$1 ORDER BY application_id").bind(target.target.organization_id).fetch_all(&mut *tx).await?;
    if apps.len() > 64 {
        return Err(AppError::Unavailable);
    }
    let caps =
        serde_json::to_value(&state.config.data_grant_policy).map_err(|_| AppError::Unavailable)?;
    let mut results = Vec::new();
    for app in apps {
        results.push(
            crate::permission_evaluation::load_subject_in_tx(
                &mut tx,
                target.target,
                app,
                &caps,
                &None,
                binding.credential_expires,
            )
            .await?
            .explanation()?,
        );
    }
    if crate::data_policies::authorize(
        &state,
        &mut tx,
        &actor,
        target.target.organization_id,
        "system:effective-authorization:read",
        false,
    )
    .await?
        != auth
    {
        return Err(AppError::conflict("读取期间管理边界变化"));
    }
    tx.commit().await?;
    Ok(Json(sized(
        json!({"target":target.target,"applications":results,"contractVersion":"platform-effective-authorization/1"}),
    )?))
}
async fn read(
    State(state): State<AppState>,
    actor: CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, AppError> {
    let mut tx = store::begin(&state.pool).await?;
    let id = uuid7::parse_uuid(&id)?;
    let ctx = context(&state, &actor, &mut tx, id, false).await?;
    let value = snapshot(&mut tx, &ctx).await?;
    if context(&state, &actor, &mut tx, id, false).await?.authority != ctx.authority {
        return Err(AppError::conflict("收缩读取期间管理边界变化"));
    }
    tx.commit().await?;
    Ok(Json(value))
}
async fn preview(
    State(state): State<AppState>,
    actor: CurrentUser,
    Path(id): Path<String>,
    headers: HeaderMap,
    ApiJson(raw): ApiJson<StrictValue>,
) -> Result<Json<Value>, AppError> {
    change(
        &state,
        &actor,
        uuid7::parse_uuid(&id)?,
        raw.0,
        true,
        &headers,
    )
    .await
    .map(Json)
}
async fn save(
    State(state): State<AppState>,
    actor: CurrentUser,
    Path(id): Path<String>,
    headers: HeaderMap,
    ApiJson(raw): ApiJson<StrictValue>,
) -> Result<Json<Value>, AppError> {
    change(
        &state,
        &actor,
        uuid7::parse_uuid(&id)?,
        raw.0,
        false,
        &headers,
    )
    .await
    .map(Json)
}

async fn change(
    state: &AppState,
    actor: &CurrentUser,
    id: Uuid,
    raw: Value,
    preview: bool,
    headers: &HeaderMap,
) -> Result<Value, AppError> {
    let mut request = Request::parse(raw)?;
    let credential = request.preview_token.take();
    if preview && credential.is_some() {
        return Err(AppError::bad_request("预览不得携带预览凭证"));
    }
    let digest = hash::sha256_hex(&serde_json::to_string(&request).map_err(anyhow::Error::from)?);
    let mut tx = store::begin(&state.pool).await?;
    let ctx = context(state, actor, &mut tx, id, true).await?;
    if !preview {
        if let Some((member, session, target, kind, old_digest, result)) =
            store::operation(&mut tx, request.operation_id).await?
        {
            if member != ctx.proof.membership_id
                || session != actor.session_id
                || target != id
                || kind != KIND
                || old_digest != digest
            {
                return Err(AppError::conflict("操作编号已绑定其他意图或身份"));
            }
            tx.commit().await?;
            return Ok(result);
        }
    }
    let before = snapshot(&mut tx, &ctx).await?;
    if before["version"] != request.expected_version {
        return Err(AppError::conflict("收缩、来源或管理边界版本已变化"));
    }
    let (_, current) = storage::load(&mut tx, id).await?;
    let plan = model::plan(&current, request.configuration());
    storage::validate(
        &mut tx,
        state,
        ctx.member.target.organization_id,
        &current,
        &plan.after,
    )
    .await?;
    let version = request.expected_version.clone();
    let token = if preview {
        let mut bytes = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut bytes);
        hex::encode(bytes)
    } else {
        credential.ok_or_else(|| AppError::bad_request("缺少预览凭证"))?
    };
    let token_hash = hash::sha256_hex(&token);
    let binding = store::PreviewBinding {
        token: &token_hash,
        operation: request.operation_id,
        actor_member: ctx.proof.membership_id,
        session: actor.session_id,
        identity: ctx.proof.identity_version,
        account: ctx.proof.account_version,
        target: id,
        kind: KIND,
        digest: &digest,
        version: &version,
    };
    if preview {
        store::preview(&mut tx, &binding).await?;
        request.preview_token = Some(token.clone());
        let mut effective = review(
            state,
            &mut tx,
            actor,
            ctx.member.target,
            &current,
            &plan.after,
        )
        .await?;
        let proof_deadline: chrono::DateTime<chrono::Utc> =
            serde_json::from_value(effective["expiresAt"].clone())
                .map_err(|_| AppError::Unavailable)?;
        let preview_deadline: chrono::DateTime<chrono::Utc> = sqlx::query_scalar(
            "UPDATE permission_change_previews SET expires_at=LEAST(expires_at,$2) WHERE token_hash=$1 RETURNING expires_at",
        ).bind(&token_hash).bind(proof_deadline).fetch_one(&mut *tx).await?;
        effective["expiresAt"] = json!(preview_deadline);
        let result = sized(
            json!({"target":ctx.member.target,"version":version,"before":current,"after":plan.after,"changes":plan.changes,"mayExpand":plan.may_expand,"effectiveImpact":{"status":"AVAILABLE","before":effective["before"],"after":effective["after"]},"canSave":true,"request":request,"previewToken":token,"expiresAt":effective["expiresAt"]}),
        )?;
        ensure_unchanged(state, actor, &mut tx, id, &ctx, &before).await?;
        ensure_review_fresh(&effective)?;
        tx.commit().await?;
        return Ok(result);
    }
    store::check_preview(&mut tx, &binding).await?;
    let reviewed = review(
        state,
        &mut tx,
        actor,
        ctx.member.target,
        &current,
        &plan.after,
    )
    .await?;
    ensure_unchanged(state, actor, &mut tx, id, &ctx, &before).await?;
    let changed = current != plan.after;
    let mut audit_id = None;
    if changed {
        let rev = storage::replace(&mut tx, &ctx.member, &plan.after).await?;
        let detail=json!({"operationId":request.operation_id,"membershipId":id,"reason":request.reason,"beforeRevision":before["revision"],"afterRevision":rev,"changesDigest":hash::sha256_hex(&plan.changes.to_string()),"mayExpand":plan.may_expand}).to_string();
        audit::write_in_tx(
            &mut tx,
            audit::AuditInfo {
                user_id: Some(actor.user_id),
                username: &actor.username,
                tenant_id: Some(ctx.member.target.tenant_id),
                organization_id: Some(ctx.member.target.organization_id),
                action: "MEMBERSHIP_CUSTOMIZATION_CHANGE",
                detail: &detail,
                ip: &audit::client_ip(headers),
                user_agent: &audit::ua_of(headers),
            },
        )
        .await?;
        audit_id=Some(sqlx::query_scalar::<_,i64>("SELECT id FROM audit_logs WHERE user_id=$1 AND action='MEMBERSHIP_CUSTOMIZATION_CHANGE' AND detail=$2").bind(actor.user_id).bind(detail).fetch_one(&mut *tx).await?);
    }
    let fresh = context(state, actor, &mut tx, id, true).await?;
    if fresh.authority != ctx.authority {
        return Err(AppError::conflict("收缩提交前管理权限已变化"));
    }
    let mut result = snapshot(&mut tx, &fresh).await?;
    result["effectiveImpact"] = reviewed;
    result["operationId"] = json!(request.operation_id);
    result["auditId"] = json!(audit_id);
    let result = sized(result)?;
    store::save_operation(&mut tx, &binding, &result).await?;
    if context(state, actor, &mut tx, id, true).await?.authority != ctx.authority {
        return Err(AppError::conflict("收缩提交前管理权限已变化"));
    }
    ensure_review_fresh(&result["effectiveImpact"])?;
    tx.commit().await.map_err(super::database_error)?;
    Ok(result)
}

fn ensure_review_fresh(review: &Value) -> Result<(), AppError> {
    let deadline: chrono::DateTime<chrono::Utc> =
        serde_json::from_value(review["expiresAt"].clone()).map_err(|_| AppError::Unavailable)?;
    if chrono::Utc::now() >= deadline {
        return Err(AppError::conflict("授权复核已过截止时间，请重新预览"));
    }
    Ok(())
}

async fn ensure_unchanged(
    state: &AppState,
    actor: &CurrentUser,
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    ctx: &Context,
    before: &Value,
) -> Result<(), AppError> {
    let fresh = context(state, actor, tx, id, true).await?;
    if fresh.authority != ctx.authority
        || snapshot(tx, &fresh).await?["version"] != before["version"]
    {
        return Err(AppError::conflict("收缩或依赖在复核期间变化"));
    }
    Ok(())
}

pub(super) async fn recover(
    state: &AppState,
    actor: &CurrentUser,
    mut tx: Transaction<'_, Postgres>,
    member: Uuid,
    session: Uuid,
    target: Uuid,
    result: Value,
) -> Result<Value, AppError> {
    let ctx = context(state, actor, &mut tx, target, true).await?;
    if member != ctx.proof.membership_id || session != actor.session_id {
        return Err(AppError::not_found("原操作结果不属于当前身份"));
    }
    tx.commit().await?;
    Ok(result)
}

#[cfg(test)]
mod tests;
