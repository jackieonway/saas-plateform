//! 独立接口目录：登记 HTTP 端点、业务操作与菜单引用。
//! 本模块维护 HTTP 端点、业务操作与菜单引用，不承载业务数据范围策略。
use crate::{
    authorization,
    error::AppError,
    extractors::{ApiJson, CurrentUser},
    state::AppState,
    util::{audit, hash, uuid7},
};
use axum::{
    extract::{DefaultBodyLimit, Path, Query, State},
    http::HeaderMap,
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{postgres::PgQueryResult, Postgres, Transaction};
use uuid::Uuid;

const MAX_BODY: usize = 1024 * 1024;
const MAX_ROUTE: usize = 300;
const MAX_TEXT: usize = 100;

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/interface-catalog", get(catalog))
        .route("/api/interface-catalog/tree", get(tree))
        .route("/api/interface-catalog/registrations", post(register))
        .route(
            "/api/interface-catalog/operations/{id}",
            axum::routing::put(update).delete(remove),
        )
        .route(
            "/api/interface-catalog/operations/{id}/integration",
            get(integration),
        )
        .layer(DefaultBodyLimit::max(MAX_BODY))
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CatalogQuery {
    application_id: Uuid,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RegistrationRequest {
    application_id: Uuid,
    menu_id: Uuid,
    name: String,
    #[serde(default)]
    remarks: Option<String>,
    method: String,
    route_template: String,
    operation_code: String,
    variant_key: String,
    function_requirement: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SettingsRequest {
    name: String,
    function_requirement: String,
    status: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct MenuReferenceRequest {
    menu_id: Uuid,
    primary: bool,
    sort_order: i32,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ReplaceReferencesRequest {
    references: Vec<MenuReferenceRequest>,
}

fn valid_method(value: &str) -> bool {
    matches!(value, "GET" | "POST" | "PUT" | "PATCH" | "DELETE")
}

fn valid_route(value: &str) -> bool {
    if value.is_empty()
        || value.len() > MAX_ROUTE
        || !value.starts_with('/')
        || value.starts_with("//")
        || value.contains(['?', '#', '\\'])
        || value.chars().any(char::is_control)
    {
        return false;
    }
    let mut depth = 0usize;
    for segment in value.split('/').skip(1) {
        if segment.is_empty() {
            continue;
        }
        if segment == ".." || segment == "." {
            return false;
        }
        if segment.starts_with('{') {
            if !segment.ends_with('}') || segment.len() <= 2 {
                return false;
            }
        } else if segment.starts_with(':') {
            if segment.len() <= 1 {
                return false;
            }
        } else if segment.matches(['{', '}', ':']).next().is_some() {
            return false;
        }
        depth += 1;
    }
    depth <= 32
}

fn valid_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_TEXT
        && value.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

fn valid_name(value: &str) -> bool {
    let trimmed = value.trim();
    !trimmed.is_empty()
        && trimmed.chars().count() <= MAX_TEXT
        && !value.chars().any(char::is_control)
}

fn validate_registration(input: &RegistrationRequest) -> Result<(), AppError> {
    let fail = || AppError::bad_request("接口登记字段不合法");
    if !uuid7::is_uuid_v7(input.application_id) || !uuid7::is_uuid_v7(input.menu_id) {
        return Err(fail());
    }
    if !valid_method(&input.method) || !valid_route(&input.route_template) {
        return Err(fail());
    }
    if !valid_name(&input.name)
        || !valid_identifier(&input.operation_code)
        || !valid_identifier(&input.variant_key)
    {
        return Err(fail());
    }
    if input.remarks.as_deref().is_some_and(|value| {
        value.chars().count() > 1000
            || value
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    }) {
        return Err(AppError::bad_request(
            "备注最多1000个字符，不能包含非法控制字符",
        ));
    }
    if input.function_requirement.as_deref().is_some_and(|value| {
        value.chars().count() > MAX_TEXT || value.chars().any(char::is_control)
    }) {
        return Err(fail());
    }
    Ok(())
}

fn validate_settings(input: &SettingsRequest) -> Result<(), AppError> {
    if !valid_name(&input.name)
        || input.function_requirement.chars().count() > MAX_TEXT
        || input.function_requirement.chars().any(char::is_control)
        || !matches!(input.status.as_str(), "ENABLED" | "DISABLED")
    {
        return Err(AppError::bad_request("接口设置字段不合法"));
    }
    Ok(())
}

fn validate_references(input: &ReplaceReferencesRequest) -> Result<(), AppError> {
    if input.references.is_empty() || input.references.len() > 128 {
        return Err(AppError::bad_request("菜单引用数量不合法"));
    }
    let mut menus = std::collections::HashSet::new();
    let mut primary = 0usize;
    for item in &input.references {
        if !uuid7::is_uuid_v7(item.menu_id)
            || !menus.insert(item.menu_id)
            || item.sort_order < 0
            || item.sort_order > 10_000
        {
            return Err(AppError::bad_request("菜单引用存在重复或字段不合法"));
        }
        if item.primary {
            primary += 1;
        }
    }
    if primary != 1 {
        return Err(AppError::bad_request("必须指定唯一主归属菜单"));
    }
    Ok(())
}

async fn application_maintainer(
    state: &AppState,
    application_id: Uuid,
    headers: &HeaderMap,
) -> Result<(), AppError> {
    let token = crate::extractors::bearer_token(headers)?;
    let unverified = jsonwebtoken::decode::<crate::util::jwt::Claims>(
        &token,
        &jsonwebtoken::DecodingKey::from_secret(state.config.jwt_secret.as_bytes()),
        &jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::HS256),
    )
    .map_err(|_| AppError::unauthorized("应用接入凭证无效"))?
    .claims;
    let expected_audience = unverified
        .aud
        .clone()
        .filter(|audience| !audience.is_empty())
        .ok_or_else(|| AppError::unauthorized("应用接入凭证缺少受众"))?;
    let claims = crate::util::jwt::verify_internal(
        &token,
        &state.config.jwt_secret,
        crate::util::jwt::InternalUse::AppSession,
        Some(&expected_audience),
    )
    .map_err(|_| AppError::unauthorized("应用接入凭证无效"))?;
    if claims.typ != "app_session" {
        return Err(AppError::unauthorized("凭证类型错误"));
    }
    let binding = crate::app_token::inspect_authorized(state, &token, &claims)
        .await?
        .ok_or_else(|| AppError::unauthorized("应用接入凭证未获授权"))?;
    if binding.application_id != application_id {
        return Err(AppError::forbidden("应用接入凭证不能维护其他应用"));
    }
    Ok(())
}

async fn begin(state: &AppState) -> Result<Transaction<'_, Postgres>, AppError> {
    let mut tx = state.pool.begin().await?;
    sqlx::query("SET LOCAL lock_timeout='3s'")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

async fn require_permission(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
    permission: &str,
) -> Result<(), AppError> {
    sqlx::query("SELECT id FROM users WHERE id=$1 FOR SHARE")
        .bind(actor.user_id)
        .execute(&mut **tx)
        .await?;
    sqlx::query("SELECT id FROM platform_sessions WHERE id=$1 FOR SHARE")
        .bind(actor.session_id)
        .execute(&mut **tx)
        .await?;
    authorization::require_employee_context_in_tx(tx, actor).await?;
    let menus = authorization::context_menu_rows_in_tx(tx, actor, None).await?;
    if !authorization::permissions_of(&menus).contains(permission) {
        return Err(AppError::forbidden("缺少接口目录管理权限"));
    }
    let _ = state;
    Ok(())
}

async fn verify_application(
    tx: &mut Transaction<'_, Postgres>,
    application_id: Uuid,
) -> Result<(), AppError> {
    let exists = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM applications WHERE id=$1 AND status='ENABLED')",
    )
    .bind(application_id)
    .fetch_one(&mut **tx)
    .await?;
    if !exists {
        return Err(AppError::bad_request("应用不存在或已停用"));
    }
    Ok(())
}

async fn verify_menu(
    tx: &mut Transaction<'_, Postgres>,
    application_id: Uuid,
    menu_id: Uuid,
) -> Result<(), AppError> {
    let kind: Option<String> = sqlx::query_scalar(
        "SELECT type FROM menus WHERE id=$1 AND application_id=$2 AND status='ENABLED'",
    )
    .bind(menu_id)
    .bind(application_id)
    .fetch_optional(&mut **tx)
    .await?;
    match kind.as_deref() {
        Some("MENU") | Some("BUTTON") => Ok(()),
        Some(_) => Err(AppError::bad_request("目录节点不能直接关联接口")),
        None => Err(AppError::bad_request("菜单不属于该应用或已停用")),
    }
}

async fn write_audit(
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
    headers: &HeaderMap,
    application_id: Uuid,
    action: &str,
    detail: &Value,
) -> Result<(), AppError> {
    audit::write_in_tx_for_app(
        tx,
        audit::AuditInfo {
            user_id: Some(actor.user_id),
            username: &actor.username,
            tenant_id: Some(actor.tenant_id),
            organization_id: Some(actor.org_id),
            action,
            detail: &detail.to_string(),
            ip: &audit::client_ip(headers),
            user_agent: &audit::ua_of(headers),
        },
        application_id,
    )
    .await
}

fn affected(result: PgQueryResult) -> Result<(), AppError> {
    if result.rows_affected() == 0 {
        Err(AppError::not_found("接口记录不存在"))
    } else {
        Ok(())
    }
}

pub(crate) async fn catalog(
    State(state): State<AppState>,
    actor: CurrentUser,
    Query(query): Query<CatalogQuery>,
) -> Result<Json<Value>, AppError> {
    let mut tx = begin(&state).await?;
    require_permission(&state, &mut tx, &actor, "system:interface").await?;
    verify_application(&mut tx, query.application_id).await?;
    let app_code: String = sqlx::query_scalar("SELECT code FROM applications WHERE id=$1")
        .bind(query.application_id)
        .fetch_one(&mut *tx)
        .await?;
    let operations: Vec<Value> = sqlx::query_scalar(
        r#"SELECT jsonb_build_object(
          'id',o.id,'applicationId',o.application_id,'name',o.name,
          'operationCode',o.operation_code,'variantKey',o.variant_key,'remarks',COALESCE(o.remarks,''),
          'functionRequirement',o.function_requirement,'status',o.status,
          'endpoint',jsonb_build_object('id',e.id,'method',e.method,'routeTemplate',e.route_template,'source',e.source,'contractDigest',e.contract_digest),
          'menuReferences',COALESCE(r.refs,'[]'::jsonb)
        )
        FROM api_operations o
        JOIN api_endpoints e ON e.id=o.endpoint_id
        LEFT JOIN LATERAL (
          SELECT jsonb_agg(jsonb_build_object('menuId',m.menu_id,'name',m.name,'path',m.path,'type',m.type,'primary',m.primary,'sortOrder',m.sort_order) ORDER BY m.sort_order,m.name) AS refs
          FROM (
            SELECT r.menu_id,mm.title AS name,mm.path,mm.type,
              EXISTS(SELECT 1 FROM api_operations po WHERE po.id=r.operation_id AND po.primary_menu_id=r.menu_id) AS primary,
              r.sort_order
            FROM api_menu_operation_refs r JOIN menus mm ON mm.id=r.menu_id WHERE r.operation_id=o.id
          ) m
        ) r ON true
        WHERE o.application_id=$1 AND o.operation_code NOT LIKE 'removed-%'
        ORDER BY o.name,o.operation_code,o.id LIMIT 1001"#,
    )
    .bind(query.application_id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(
        json!({"applicationId":query.application_id,"operations":operations}),
    ))
}

pub(crate) async fn tree(
    State(state): State<AppState>,
    actor: CurrentUser,
    Query(query): Query<CatalogQuery>,
) -> Result<Json<Value>, AppError> {
    let mut tx = begin(&state).await?;
    require_permission(&state, &mut tx, &actor, "system:interface").await?;
    verify_application(&mut tx, query.application_id).await?;
    let nodes: Vec<Value> = sqlx::query_scalar(
        r#"SELECT jsonb_build_object('id',id,'parentId',parent_id,'name',title,'path',path,'type',type,'permission',COALESCE(permission,''),'sortOrder',sort_order)
           FROM menus WHERE application_id=$1 AND status='ENABLED' AND type IN ('DIR','MENU','BUTTON')
           ORDER BY sort_order,id LIMIT 2001"#,
    )
    .bind(query.application_id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(
        json!({"applicationId":query.application_id,"nodes":nodes}),
    ))
}

pub(crate) async fn register(
    State(state): State<AppState>,
    actor: CurrentUser,
    headers: HeaderMap,
    ApiJson(input): ApiJson<RegistrationRequest>,
) -> Result<Json<Value>, AppError> {
    validate_registration(&input)?;
    if input.operation_code.starts_with("native-") || input.operation_code.starts_with("removed-") {
        return Err(AppError::bad_request("操作编号使用了系统保留前缀"));
    }
    let digest = contract_digest(
        &input.method,
        &input.route_template,
        &input.operation_code,
        &input.variant_key,
    );
    let mut tx = begin(&state).await?;
    sqlx::query("SELECT pg_advisory_xact_lock(764351204988214)")
        .execute(&mut *tx)
        .await?;
    let platform_write =
        crate::membership_lifecycle::access::is_actual_platform_root_in_tx(&mut tx, &actor).await?;
    if platform_write {
        require_permission(&state, &mut tx, &actor, "system:interface:write").await?;
    } else {
        application_maintainer(&state, input.application_id, &headers).await?;
    }
    verify_application(&mut tx, input.application_id).await?;
    verify_menu(&mut tx, input.application_id, input.menu_id).await?;
    let existing_operation: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM api_operations WHERE application_id=$1 AND operation_code=$2",
    )
    .bind(input.application_id)
    .bind(&input.operation_code)
    .fetch_optional(&mut *tx)
    .await?;
    if existing_operation.is_some() {
        return Err(AppError::conflict("操作编号已存在，请引用现有接口"));
    }
    let endpoint_id: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM api_endpoints WHERE application_id=$1 AND method=$2 AND route_template=$3",
    )
    .bind(input.application_id)
    .bind(&input.method)
    .bind(&input.route_template)
    .fetch_optional(&mut *tx)
    .await?;
    let endpoint_id = if let Some(endpoint_id) = endpoint_id {
        endpoint_id
    } else {
        let endpoint_id = uuid7::new_uuid();
        sqlx::query(
            "INSERT INTO api_endpoints(id,application_id,method,route_template,source,contract_digest) VALUES($1,$2,$3,$4,'MANUAL',$5)",
        )
        .bind(endpoint_id)
        .bind(input.application_id)
        .bind(&input.method)
        .bind(&input.route_template)
        .bind(&digest)
        .execute(&mut *tx)
        .await?;
        endpoint_id
    };
    let duplicate: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM api_operations WHERE endpoint_id=$1 AND variant_key=$2)",
    )
    .bind(endpoint_id)
    .bind(&input.variant_key)
    .fetch_one(&mut *tx)
    .await?;
    if duplicate {
        return Err(AppError::conflict("接口业务变体已存在，请引用现有接口"));
    }
    let operation_id = {
        let operation_id = uuid7::new_uuid();
        sqlx::query(
            "INSERT INTO api_operations(id,application_id,endpoint_id,operation_code,variant_key,name,function_requirement,primary_menu_id,remarks) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)",
        )
        .bind(operation_id)
        .bind(input.application_id)
        .bind(endpoint_id)
        .bind(&input.operation_code)
        .bind(&input.variant_key)
        .bind(input.name.trim())
        .bind(input.function_requirement.as_deref().unwrap_or(""))
        .bind(input.menu_id)
        .bind(input.remarks.as_deref().unwrap_or_default().trim())
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO api_menu_operation_refs(application_id,menu_id,operation_id,sort_order) VALUES($1,$2,$3,0)",
        )
        .bind(input.application_id)
        .bind(input.menu_id)
        .bind(operation_id)
        .execute(&mut *tx)
        .await?;
        operation_id
    };
    write_audit(
        &mut tx,
        &actor,
        &headers,
        input.application_id,
        "API_CATALOG_CHANGE",
        &json!({"operation":"REGISTER","operationId":operation_id}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"operationId":operation_id})))
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct UpdateRequest {
    registration: RegistrationRequest,
    status: String,
    references: Vec<MenuReferenceRequest>,
}

/// 名称、菜单引用、能力和手工端点在同一事务维护。
pub(crate) async fn update(
    State(state): State<AppState>,
    actor: CurrentUser,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    ApiJson(input): ApiJson<UpdateRequest>,
) -> Result<Json<Value>, AppError> {
    let r = &input.registration;
    validate_registration(r)?;
    validate_settings(&SettingsRequest {
        name: r.name.clone(),
        function_requirement: r.function_requirement.clone().unwrap_or_default(),
        status: input.status.clone(),
    })?;
    validate_references(&ReplaceReferencesRequest {
        references: input.references.clone(),
    })?;
    if !input
        .references
        .iter()
        .any(|v| v.primary && v.menu_id == r.menu_id)
    {
        return Err(AppError::bad_request("主菜单与引用不一致"));
    }
    let mut tx = begin(&state).await?;
    let app = operation_application(&mut tx, id).await?;
    if app != r.application_id {
        return Err(AppError::bad_request("不能修改接口所属应用"));
    }
    if crate::membership_lifecycle::access::is_actual_platform_root_in_tx(&mut tx, &actor).await? {
        require_permission(&state, &mut tx, &actor, "system:interface:write").await?;
    } else {
        application_maintainer(&state, app, &headers).await?;
    }
    // 与启动同步使用同一锁，删除/编辑不会与启动登记交错。
    sqlx::query("SELECT pg_advisory_xact_lock(764351204988214)")
        .execute(&mut *tx)
        .await?;
    operation_application(&mut tx, id).await?;
    let old:(String,String,String,String)=sqlx::query_as("SELECT o.operation_code,o.variant_key,e.method,e.route_template FROM api_operations o JOIN api_endpoints e ON e.id=o.endpoint_id WHERE o.id=$1 FOR UPDATE OF o")
        .bind(id).fetch_one(&mut *tx).await?;
    let native = old.0.starts_with("native-");
    if native
        && (r.operation_code != old.0
            || r.variant_key != old.1
            || r.method != old.2
            || r.route_template != old.3)
    {
        return Err(AppError::bad_request(
            "原生接口的方法、路径、操作编号和变体由代码维护",
        ));
    }
    if !native
        && (r.operation_code.starts_with("native-") || r.operation_code.starts_with("removed-"))
    {
        return Err(AppError::bad_request("操作编号使用了系统保留前缀"));
    }
    for reference in &input.references {
        verify_menu(&mut tx, app, reference.menu_id).await?;
    }
    let conflict:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM api_operations o JOIN api_endpoints e ON e.id=o.endpoint_id WHERE o.application_id=$1 AND o.id<>$2 AND (o.operation_code=$3 OR (e.method=$4 AND e.route_template=$5 AND o.variant_key=$6)))")
        .bind(app).bind(id).bind(&r.operation_code).bind(&r.method).bind(&r.route_template).bind(&r.variant_key).fetch_one(&mut *tx).await?;
    if conflict {
        return Err(AppError::conflict("操作编号或接口业务变体已存在"));
    }
    let digest = contract_digest(
        &r.method,
        &r.route_template,
        &r.operation_code,
        &r.variant_key,
    );
    let endpoint:Uuid=sqlx::query_scalar("INSERT INTO api_endpoints(id,application_id,method,route_template,source,contract_digest) VALUES($1,$2,$3,$4,'MANUAL',$5) ON CONFLICT(application_id,method,route_template) DO UPDATE SET updated_at=api_endpoints.updated_at RETURNING id")
        .bind(uuid7::new_uuid()).bind(app).bind(&r.method).bind(&r.route_template).bind(&digest).fetch_one(&mut *tx).await?;
    sqlx::query("UPDATE api_operations SET endpoint_id=$2,operation_code=$3,variant_key=$4,name=$5,function_requirement=$6,status=$7,primary_menu_id=$8,remarks=COALESCE($9,remarks),config_version=config_version+1,updated_at=clock_timestamp() WHERE id=$1")
        .bind(id).bind(endpoint).bind(&r.operation_code).bind(&r.variant_key).bind(r.name.trim()).bind(r.function_requirement.as_deref().unwrap_or("")).bind(&input.status).bind(r.menu_id).bind(r.remarks.as_deref().map(str::trim)).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM api_menu_operation_refs WHERE operation_id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    for v in &input.references {
        sqlx::query("INSERT INTO api_menu_operation_refs(application_id,menu_id,operation_id,sort_order) VALUES($1,$2,$3,$4)").bind(app).bind(v.menu_id).bind(id).bind(v.sort_order).execute(&mut *tx).await?;
    }
    write_audit(
        &mut tx,
        &actor,
        &headers,
        app,
        "API_CATALOG_CHANGE",
        &json!({"operation":"UPDATE","operationId":id}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"saved":true})))
}

pub(crate) async fn remove(
    State(state): State<AppState>,
    actor: CurrentUser,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, AppError> {
    let mut tx = begin(&state).await?;
    let app = operation_application(&mut tx, id).await?;
    if crate::membership_lifecycle::access::is_actual_platform_root_in_tx(&mut tx, &actor).await? {
        require_permission(&state, &mut tx, &actor, "system:interface:write").await?;
    } else {
        application_maintainer(&state, app, &headers).await?;
    }
    sqlx::query("SELECT pg_advisory_xact_lock(764351204988214)")
        .execute(&mut *tx)
        .await?;
    operation_application(&mut tx, id).await?;
    let code: String =
        sqlx::query_scalar("SELECT operation_code FROM api_operations WHERE id=$1 FOR UPDATE")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
    // 保留移除记录作为原生启动同步的墓碑；手工操作可以重新登记原操作编号。
    let removed_code = if code.starts_with("native-") {
        format!("removed-{code}")
    } else {
        format!("removed-{}", id.simple())
    };
    sqlx::query("UPDATE api_operations SET operation_code=$2,variant_key=$3,status='DISABLED',primary_menu_id=NULL,updated_at=clock_timestamp(),config_version=config_version+1 WHERE id=$1")
        .bind(id).bind(removed_code).bind(format!("removed-{}",id.simple())).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM api_menu_operation_refs WHERE operation_id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    write_audit(
        &mut tx,
        &actor,
        &headers,
        app,
        "API_CATALOG_CHANGE",
        &json!({"operation":"DELETE","operationId":id,"operationCode":code}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"deleted":true})))
}

pub(crate) async fn integration(
    State(state): State<AppState>,
    actor: CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, AppError> {
    let mut tx = begin(&state).await?;
    require_permission(&state, &mut tx, &actor, "system:interface").await?;
    let value: Option<Value> = sqlx::query_scalar(
        r#"SELECT jsonb_build_object(
             'operationId',o.id,'applicationId',o.application_id,'operationCode',o.operation_code,
             'variantKey',o.variant_key,'functionRequirement',o.function_requirement,
             'endpoint',jsonb_build_object('source',e.source,'contractDigest',e.contract_digest,'method',e.method,'routeTemplate',e.route_template)
           ) FROM api_operations o
           JOIN api_endpoints e ON e.id=o.endpoint_id
           WHERE o.id=$1"#,
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let value = value.ok_or_else(|| AppError::not_found("接口操作不存在"))?;
    tx.commit().await?;
    Ok(Json(value))
}

pub(crate) async fn operation_application(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
) -> Result<Uuid, AppError> {
    sqlx::query_scalar::<_, Uuid>("SELECT application_id FROM api_operations o WHERE id=$1 AND operation_code NOT LIKE 'removed-%'")
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| AppError::not_found("接口操作不存在"))
}

fn contract_digest(
    method: &str,
    route_template: &str,
    operation_code: &str,
    variant_key: &str,
) -> String {
    hash::sha256_hex(&format!(
        "{method}\n{route_template}\n{operation_code}\n{variant_key}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interface_catalog_accepts_only_supported_http_methods_and_templates() {
        for method in ["GET", "POST", "PUT", "PATCH", "DELETE"] {
            assert!(valid_method(method));
        }
        assert!(!valid_method("HEAD"));
        assert!(valid_route("/api/orders/{id}"));
        assert!(valid_route("/api/orders/:id"));
        for route in [
            "",
            "//api/orders",
            "/api/orders?x=1",
            "/api/../secret",
            "/api/{id",
            "/api/a{b}",
        ] {
            assert!(!valid_route(route), "{route}");
        }
    }

    #[test]
    fn operation_identity_enforces_stable_lowercase_keys() {
        assert!(valid_identifier("employee-member-read"));
        for key in ["Employee", "1ok", "", "-bad", "has space"] {
            assert!(!valid_identifier(key), "{key}");
        }
    }

    #[test]
    fn registration_rejects_client_capability_fields() {
        let base = json!({"applicationId": Uuid::now_v7(), "menuId": Uuid::now_v7(),
            "name":"员工列表", "method":"GET", "routeTemplate":"/api/users",
            "operationCode":"employee-list", "variantKey":"employee"});
        let valid: RegistrationRequest = serde_json::from_value(base.clone()).unwrap();
        assert!(validate_registration(&valid).is_ok());
        for (key, value) in [
            ("supportsDataPermission", json!(true)),
            ("resource", json!("employee-member")),
            ("action", json!("read")),
        ] {
            let mut forged = base.clone();
            forged[key] = value;
            assert!(serde_json::from_value::<RegistrationRequest>(forged).is_err());
        }
        let settings =
            json!({"name":"员工列表", "functionRequirement":"system:user", "status":"ENABLED"});
        assert!(serde_json::from_value::<SettingsRequest>(settings.clone()).is_ok());
        let mut forged = settings;
        forged["supportsDataPermission"] = json!(true);
        assert!(serde_json::from_value::<SettingsRequest>(forged).is_err());
    }

    #[test]
    fn remarks_accept_multiline_text_and_reject_oversize_or_control_characters() {
        let request = |remarks| RegistrationRequest {
            application_id: Uuid::now_v7(),
            menu_id: Uuid::now_v7(),
            name: "权限预览".into(),
            remarks: Some(remarks),
            method: "POST".into(),
            route_template: "/api/preview".into(),
            operation_code: "preview".into(),
            variant_key: "default".into(),
            function_requirement: None,
        };
        assert!(validate_registration(&request("POST查询\n不提交变更".into())).is_ok());
        assert!(validate_registration(&request("备".repeat(1001))).is_err());
        assert!(validate_registration(&request("包含\0控制字符".into())).is_err());
        assert!(validate_registration(&request(String::new())).is_ok());
    }

    #[test]
    fn menu_references_require_one_primary_and_unique_menus() {
        let first = Uuid::now_v7();
        let second = Uuid::now_v7();
        let valid = ReplaceReferencesRequest {
            references: vec![
                MenuReferenceRequest {
                    menu_id: first,
                    primary: true,
                    sort_order: 0,
                },
                MenuReferenceRequest {
                    menu_id: second,
                    primary: false,
                    sort_order: 1,
                },
            ],
        };
        assert!(validate_references(&valid).is_ok());
        let duplicate = ReplaceReferencesRequest {
            references: vec![
                MenuReferenceRequest {
                    menu_id: first,
                    primary: true,
                    sort_order: 0,
                },
                MenuReferenceRequest {
                    menu_id: first,
                    primary: false,
                    sort_order: 1,
                },
            ],
        };
        assert!(validate_references(&duplicate).is_err());
        let missing_primary = ReplaceReferencesRequest {
            references: vec![MenuReferenceRequest {
                menu_id: first,
                primary: false,
                sort_order: 0,
            }],
        };
        assert!(validate_references(&missing_primary).is_err());
    }
}
