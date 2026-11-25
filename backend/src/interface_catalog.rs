//! 独立接口目录：登记 HTTP 端点、业务操作、菜单引用及数据权限接入证据。
//! 本模块只维护目录与核验事实，不直接授予运行时数据权限。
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
const MAX_CONDITIONS: usize = 128;

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/interface-catalog", get(catalog))
        .route("/api/interface-catalog/tree", get(tree))
        .route("/api/interface-catalog/registrations", post(register))
        .route(
            "/api/interface-catalog/operations/{id}/settings",
            axum::routing::put(update_settings),
        )
        .route(
            "/api/interface-catalog/operations/{id}/menu-references",
            axum::routing::put(replace_references),
        )
        .route(
            "/api/interface-catalog/operations/{id}/integration",
            get(integration),
        )
        .route(
            "/api/interface-catalog/operations/{id}/integration-verifications",
            post(verify_integration),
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
    method: String,
    route_template: String,
    operation_code: String,
    variant_key: String,
    function_requirement: Option<String>,
    supports_data_permission: bool,
    resource: Option<String>,
    action: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SettingsRequest {
    name: String,
    function_requirement: String,
    status: String,
    supports_data_permission: bool,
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

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct VerificationRequest {
    integration_status: String,
    verified_conditions: Vec<Value>,
    binding: Option<String>,
    verified_contract_digest: Option<String>,
    verification_evidence: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IntegrationStatus {
    Pending,
    Ready,
    Invalid,
}

impl IntegrationStatus {
    fn parse(value: &str) -> Result<Self, AppError> {
        match value {
            "PENDING" => Ok(Self::Pending),
            "READY" => Ok(Self::Ready),
            "INVALID" => Ok(Self::Invalid),
            _ => Err(AppError::bad_request("执行接入状态不合法")),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "PENDING",
            Self::Ready => "READY",
            Self::Invalid => "INVALID",
        }
    }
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

fn valid_conditions(values: &[Value]) -> bool {
    if values.is_empty() || values.len() > MAX_CONDITIONS {
        return false;
    }
    values.iter().all(|value| {
        value.is_object()
            && !value.as_object().is_some_and(|object| object.is_empty())
            && serde_json::to_string(value).is_ok_and(|text| text.len() <= 8192)
    })
}

fn valid_digest(value: Option<&str>) -> bool {
    value.is_some_and(|digest| {
        digest.len() == 64
            && digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

fn valid_binding(value: Option<&str>) -> bool {
    value.is_some_and(|binding| valid_name(binding))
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
    if input.function_requirement.as_deref().is_some_and(|value| {
        value.chars().count() > MAX_TEXT || value.chars().any(char::is_control)
    }) {
        return Err(fail());
    }
    if input.resource.is_some() != input.action.is_some()
        || input
            .resource
            .as_deref()
            .is_some_and(|value| !valid_identifier(value))
        || input
            .action
            .as_deref()
            .is_some_and(|value| !valid_identifier(value))
    {
        return Err(fail());
    }
    if input.supports_data_permission && input.resource.is_none() {
        return Err(AppError::bad_request(
            "支持数据权限的接口必须提供数据权限键",
        ));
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

fn validate_verification(input: &VerificationRequest) -> Result<IntegrationStatus, AppError> {
    let status = IntegrationStatus::parse(&input.integration_status)?;
    if input.verification_evidence.chars().count() > 2000
        || input.verification_evidence.chars().any(char::is_control)
        || input.binding.as_deref().is_some_and(|value| {
            value.chars().count() > MAX_TEXT || value.chars().any(char::is_control)
        })
    {
        return Err(AppError::bad_request("核验证据或执行绑定不合法"));
    }
    if status == IntegrationStatus::Ready
        && (!valid_conditions(&input.verified_conditions)
            || !valid_digest(input.verified_contract_digest.as_deref())
            || !valid_binding(input.binding.as_deref()))
    {
        return Err(AppError::bad_request(
            "READY 必须具备已核验条件、合同摘要和执行绑定",
        ));
    }
    Ok(status)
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
    let Some(application) = state
        .config
        .data_grant_policy
        .applications
        .iter()
        .find(|application| application.application_id == application_id)
    else {
        return Err(AppError::forbidden("应用未获接口目录维护授权"));
    };
    let client_id = binding.client_id.parse::<Uuid>().ok();
    if !client_id.is_some_and(|id| application.catalog_maintainers.contains(&id)) {
        return Err(AppError::forbidden("应用接入凭证不能维护接口目录"));
    }
    Ok(())
}

async fn application_verifier(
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
        return Err(AppError::forbidden("应用接入凭证不能核验其他应用"));
    }
    let Some(application) = state
        .config
        .data_grant_policy
        .applications
        .iter()
        .find(|application| application.application_id == application_id)
    else {
        return Err(AppError::forbidden("应用未获执行核验授权"));
    };
    let client_id = binding.client_id.parse::<Uuid>().ok();
    if !client_id.is_some_and(|id| application.catalog_verifiers.contains(&id)) {
        return Err(AppError::forbidden("应用接入凭证不能登记核验结果"));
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
    let operations: Vec<Value> = sqlx::query_scalar(
        r#"SELECT jsonb_build_object(
          'id',o.id,'applicationId',o.application_id,'name',o.name,
          'operationCode',o.operation_code,'variantKey',o.variant_key,
          'functionRequirement',o.function_requirement,'status',o.status,
          'supportsDataPermission',o.supports_data_permission,
          'endpoint',jsonb_build_object('id',e.id,'method',e.method,'routeTemplate',e.route_template,'source',e.source),
          'capability',c.capability,
          'menuReferences',COALESCE(r.refs,'[]'::jsonb)
        )
        FROM api_operations o
        JOIN api_endpoints e ON e.id=o.endpoint_id
        LEFT JOIN LATERAL (
          SELECT jsonb_build_object(
            'resource',c.resource,'action',c.action,'requestedConditions',c.requested_conditions,
            'verifiedConditions',c.verified_conditions,'binding',c.binding,
            'integrationStatus',c.integration_status,'verifiedContractDigest',c.verified_contract_digest,
            'verificationEvidence',c.verification_evidence,'version',c.version
          ) AS capability FROM api_operation_data_capabilities c WHERE c.operation_id=o.id
        ) c ON true
        LEFT JOIN LATERAL (
          SELECT jsonb_agg(jsonb_build_object('menuId',m.menu_id,'name',m.name,'path',m.path,'type',m.type,'primary',m.primary,'sortOrder',m.sort_order) ORDER BY m.sort_order,m.name) AS refs
          FROM (
            SELECT r.menu_id,mm.name,mm.path,mm.type,
              EXISTS(SELECT 1 FROM api_operations po WHERE po.id=r.operation_id AND po.primary_menu_id=r.menu_id) AS primary,
              r.sort_order
            FROM api_menu_operation_refs r JOIN menus mm ON mm.id=r.menu_id WHERE r.operation_id=o.id
          ) m
        ) r ON true
        WHERE o.application_id=$1 ORDER BY o.name,o.operation_code,o.id LIMIT 1001"#,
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
    let digest = contract_digest(
        &input.method,
        &input.route_template,
        &input.operation_code,
        &input.variant_key,
    );
    let mut tx = begin(&state).await?;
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
    let operation_id = {
        let operation_id = uuid7::new_uuid();
        sqlx::query(
            "INSERT INTO api_operations(id,application_id,endpoint_id,operation_code,variant_key,name,function_requirement,supports_data_permission,primary_menu_id) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)",
        )
        .bind(operation_id)
        .bind(input.application_id)
        .bind(endpoint_id)
        .bind(&input.operation_code)
        .bind(&input.variant_key)
        .bind(input.name.trim())
        .bind(input.function_requirement.as_deref().unwrap_or(""))
        .bind(input.supports_data_permission)
        .bind(input.menu_id)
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
    if input.supports_data_permission {
        let (resource, action) = match (input.resource.as_deref(), input.action.as_deref()) {
            (Some(resource), Some(action)) => (resource, action),
            _ => return Err(AppError::bad_request("支持数据权限必须提供权限键")),
        };
        let requested = json!([{"type":"PENDING_CONFIGURATION"}]);
        sqlx::query(
            "INSERT INTO api_operation_data_capabilities(id,application_id,operation_id,resource,action,requested_conditions,verified_conditions,integration_status,verification_evidence) VALUES($1,$2,$3,$4,$5,$6,'[]'::jsonb,'PENDING','')",
        )
        .bind(uuid7::new_uuid())
        .bind(input.application_id)
        .bind(operation_id)
        .bind(resource)
        .bind(action)
        .bind(&requested)
        .execute(&mut *tx)
        .await?;
    }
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

pub(crate) async fn update_settings(
    State(state): State<AppState>,
    actor: CurrentUser,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    ApiJson(input): ApiJson<SettingsRequest>,
) -> Result<Json<Value>, AppError> {
    validate_settings(&input)?;
    if !uuid7::is_uuid_v7(id) {
        return Err(AppError::bad_request("操作ID不合法"));
    }
    let mut tx = begin(&state).await?;
    let application_id = operation_application(&mut tx, id).await?;
    let platform_write =
        crate::membership_lifecycle::access::is_actual_platform_root_in_tx(&mut tx, &actor).await?;
    if platform_write {
        require_permission(&state, &mut tx, &actor, "system:interface:write").await?;
    } else {
        application_maintainer(&state, application_id, &headers).await?;
    }
    let result = sqlx::query(
        "UPDATE api_operations SET name=$2,function_requirement=$3,status=$4,supports_data_permission=$5,config_version=config_version+1,updated_at=clock_timestamp() WHERE id=$1",
    )
    .bind(id)
    .bind(input.name.trim())
    .bind(&input.function_requirement)
    .bind(&input.status)
    .bind(input.supports_data_permission)
    .execute(&mut *tx)
    .await?;
    affected(result)?;
    if !input.supports_data_permission {
        sqlx::query("DELETE FROM api_operation_data_capabilities WHERE operation_id=$1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    } else if sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM api_operation_data_capabilities WHERE operation_id=$1)",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?
    {
        sqlx::query("UPDATE api_operation_data_capabilities SET integration_status=CASE WHEN integration_status='READY' THEN 'INVALID' ELSE integration_status END,version=version+1,updated_at=clock_timestamp() WHERE operation_id=$1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    write_audit(
        &mut tx,
        &actor,
        &headers,
        application_id,
        "API_CATALOG_CHANGE",
        &json!({"operation":"SETTINGS","operationId":id}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"saved":true})))
}

pub(crate) async fn replace_references(
    State(state): State<AppState>,
    actor: CurrentUser,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    ApiJson(input): ApiJson<ReplaceReferencesRequest>,
) -> Result<Json<Value>, AppError> {
    validate_references(&input)?;
    if !uuid7::is_uuid_v7(id) {
        return Err(AppError::bad_request("操作ID不合法"));
    }
    let mut tx = begin(&state).await?;
    let application_id = operation_application(&mut tx, id).await?;
    let platform_write =
        crate::membership_lifecycle::access::is_actual_platform_root_in_tx(&mut tx, &actor).await?;
    if platform_write {
        require_permission(&state, &mut tx, &actor, "system:interface:write").await?;
    } else {
        application_maintainer(&state, application_id, &headers).await?;
    }
    for item in &input.references {
        verify_menu(&mut tx, application_id, item.menu_id).await?;
    }
    sqlx::query("DELETE FROM api_menu_operation_refs WHERE operation_id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let mut primary = None;
    for item in &input.references {
        sqlx::query(
            "INSERT INTO api_menu_operation_refs(application_id,menu_id,operation_id,sort_order) VALUES($1,$2,$3,$4)",
        )
        .bind(application_id)
        .bind(item.menu_id)
        .bind(id)
        .bind(item.sort_order)
        .execute(&mut *tx)
        .await?;
        if item.primary {
            primary = Some(item.menu_id);
        }
    }
    let primary = primary.ok_or_else(|| AppError::bad_request("必须指定唯一主归属菜单"))?;
    sqlx::query("UPDATE api_operations SET primary_menu_id=$2,config_version=config_version+1,updated_at=clock_timestamp() WHERE id=$1")
        .bind(id)
        .bind(primary)
        .execute(&mut *tx)
        .await?;
    write_audit(
        &mut tx,
        &actor,
        &headers,
        application_id,
        "API_CATALOG_CHANGE",
        &json!({"operation":"REFERENCES","operationId":id,"menus":input.references.iter().map(|item|item.menu_id).collect::<Vec<_>>()}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"saved":true})))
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
             'operationId',o.id,'supportsDataPermission',o.supports_data_permission,
             'capability',c.capability
           ) FROM api_operations o
           LEFT JOIN LATERAL (
             SELECT jsonb_build_object('resource',c.resource,'action',c.action,
               'requestedConditions',c.requested_conditions,'verifiedConditions',c.verified_conditions,
               'binding',c.binding,'integrationStatus',c.integration_status,
               'verifiedContractDigest',c.verified_contract_digest,'verificationEvidence',c.verification_evidence,
               'version',c.version) AS capability
             FROM api_operation_data_capabilities c WHERE c.operation_id=o.id
           ) c ON true WHERE o.id=$1"#,
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    value
        .ok_or_else(|| AppError::not_found("接口操作不存在"))
        .map(Json)
}

pub(crate) async fn verify_integration(
    State(state): State<AppState>,
    actor: CurrentUser,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    ApiJson(input): ApiJson<VerificationRequest>,
) -> Result<Json<Value>, AppError> {
    let status = validate_verification(&input)?;
    if !uuid7::is_uuid_v7(id) {
        return Err(AppError::bad_request("操作ID不合法"));
    }
    let mut tx = begin(&state).await?;
    let application_id = operation_application(&mut tx, id).await?;
    let platform_verify =
        crate::membership_lifecycle::access::is_actual_platform_root_in_tx(&mut tx, &actor).await?;
    if platform_verify {
        require_permission(&state, &mut tx, &actor, "system:interface:verify").await?;
    } else {
        application_verifier(&state, application_id, &headers).await?;
    }
    let supports = sqlx::query_scalar::<_, bool>(
        "SELECT supports_data_permission FROM api_operations WHERE id=$1",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::not_found("接口操作不存在"))?;
    if !supports {
        return Err(AppError::bad_request(
            "接口未声明支持数据权限，不能核验执行接入",
        ));
    }
    let result = sqlx::query(
        "UPDATE api_operation_data_capabilities SET integration_status=$2,verified_conditions=$3,binding=$4,verified_contract_digest=$5,verification_evidence=$6,version=version+1,updated_at=clock_timestamp() WHERE operation_id=$1",
    )
    .bind(id)
    .bind(status.as_str())
    .bind(&input.verified_conditions)
    .bind(input.binding.as_deref())
    .bind(input.verified_contract_digest.as_deref())
    .bind(&input.verification_evidence)
    .execute(&mut *tx)
    .await?;
    affected(result)?;
    write_audit(
        &mut tx,
        &actor,
        &headers,
        application_id,
        "API_CATALOG_CHANGE",
        &json!({"operation":"VERIFY","operationId":id,"integrationStatus":status.as_str()}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(json!({"integrationStatus":status.as_str()})))
}

async fn operation_application(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
) -> Result<Uuid, AppError> {
    sqlx::query_scalar::<_, Uuid>("SELECT application_id FROM api_operations WHERE id=$1")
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
    fn registration_requires_capability_key_when_supports_data_permission() {
        let base = RegistrationRequest {
            application_id: Uuid::now_v7(),
            menu_id: Uuid::now_v7(),
            name: "员工列表".into(),
            method: "GET".into(),
            route_template: "/api/users".into(),
            operation_code: "employee-list".into(),
            variant_key: "employee".into(),
            function_requirement: None,
            supports_data_permission: true,
            resource: None,
            action: None,
        };
        assert!(validate_registration(&base).is_err());
        let mut valid = base;
        valid.resource = Some("employee-member".into());
        valid.action = Some("read".into());
        assert!(validate_registration(&valid).is_ok());
        let wrong_method = RegistrationRequest {
            method: "TRACE".into(),
            ..valid.clone()
        };
        assert!(validate_registration(&wrong_method).is_err());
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

    #[test]
    fn verification_cannot_skip_ready_evidence_requirements() {
        let digest = hash::sha256_hex("contract");
        let ready = VerificationRequest {
            integration_status: "READY".into(),
            verified_conditions: vec![json!({"type":"ORGANIZATION_SUBTREE"})],
            binding: Some("platform-auth-v2".into()),
            verified_contract_digest: Some(digest.clone()),
            verification_evidence: "allow and deny paths verified".into(),
        };
        assert_eq!(
            validate_verification(&ready).unwrap(),
            IntegrationStatus::Ready
        );
        let mut missing = ready.clone();
        missing.verified_conditions.clear();
        assert!(validate_verification(&missing).is_err());
        let mut wrong_digest = ready;
        wrong_digest.verified_contract_digest = Some("xyz".into());
        assert!(validate_verification(&wrong_digest).is_err());
        let pending = VerificationRequest {
            integration_status: "PENDING".into(),
            verified_conditions: vec![],
            binding: None,
            verified_contract_digest: None,
            verification_evidence: "".into(),
        };
        assert_eq!(
            validate_verification(&pending).unwrap(),
            IntegrationStatus::Pending
        );
    }
}
