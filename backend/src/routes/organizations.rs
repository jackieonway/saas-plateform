use crate::util::uuid7::ParseUuid7;
use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::error::AppError;
use crate::extractors::{ApiJson, CurrentUser, RequirePermission};
use crate::organization_rules;
use crate::routes::contact::{Contact, ContactUpdate};
use crate::routes::onboarding;
use crate::routes::tenants::validate_coordinates;
use crate::state::AppState;
use crate::util::{audit, tree};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/organizations/account-operations/{operationId}",
            get(get_account_operation).post(recover_account_operation),
        )
        .route("/api/organizations/tree", get(tree_handler))
        .route("/api/organizations", post(create))
        .route("/api/organizations/{id}", put(update).delete(delete))
        .route("/api/organizations/{id}/status", put(update_status))
        .route(
            "/api/organizations/{id}/deletion-preview",
            get(deletion_preview),
        )
        .route(
            "/api/organizations/{id}/initialize-administrator",
            post(initialize_administrator),
        )
        .route(
            "/api/organizations/{id}/authorizations",
            get(get_authorizations).put(put_authorizations),
        )
}

#[derive(sqlx::FromRow)]
struct OrgRow {
    id: Uuid,
    tenant_id: Uuid,
    parent_id: Option<Uuid>,
    name: String,
    code: String,
    organization_type: String,
    contact_name: String,
    contact_phone: String,
    contact_email: String,
    sort_order: i32,
    description: String,
    status: String,
    expires_at: Option<DateTime<Utc>>,
    province: String,
    city: String,
    district: String,
    township: String,
    village: String,
    address: String,
    longitude: Option<f64>,
    latitude: Option<f64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TreeQuery {
    tenant_id: String,
    #[serde(default)]
    purpose: Option<String>,
}

const ORG_SELECT: &str = "SELECT o.id, o.tenant_id, o.parent_id, o.name, COALESCE(o.code,'') AS code, o.organization_type, o.contact_name, o.contact_phone, o.contact_email, \
 o.sort_order, COALESCE(o.description,'') AS description, o.status, o.expires_at, \
 o.province, o.city, o.district, o.township, o.village, o.address, o.longitude, o.latitude";

/// Keep ordinary edit/no-op comparisons limited to this locked object's fields.
async fn org_configuration_snapshot(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
) -> Result<(Uuid, Value), AppError> {
    let (tenant_id, parent_id, name, code, organization_type, status, expires_at): (
        Uuid,
        Option<Uuid>,
        String,
        String,
        String,
        String,
        Option<DateTime<Utc>>,
    ) = sqlx::query_as(
        "SELECT tenant_id,parent_id,name,COALESCE(code,''),organization_type,status,expires_at \
         FROM organizations WHERE id=$1 FOR NO KEY UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| AppError::not_found("组织不存在"))?;
    let configuration: String = sqlx::query_scalar(
        "SELECT jsonb_build_array(name,code,organization_type,status,expires_at,sort_order,contact_name,contact_phone,contact_email, \
         description,province,city,district,township,village,address,longitude,latitude)::text FROM organizations WHERE id=$1",
    ).bind(id).fetch_one(&mut **tx).await?;
    Ok((
        tenant_id,
        json!({
            "id": id, "tenantId": tenant_id, "parentId": parent_id, "name": name, "code": code,
            "organizationType": organization_type, "status": status, "expiresAt": expires_at,
            "configurationHash": crate::util::hash::sha256_hex(&configuration),
        }),
    ))
}

/// The caller holds this organization's row lock. The platform root is the
/// only cross-tenant administration context, so losing it locks out recovery
/// through every ordinary management endpoint as well.
async fn is_platform_root_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
) -> Result<bool, AppError> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM organizations o JOIN tenants t ON t.id=o.tenant_id \
         WHERE o.id=$1 AND o.parent_id IS NULL AND t.is_platform)",
    )
    .bind(id)
    .fetch_one(&mut **tx)
    .await?)
}

/// Subtree totals preserve the extent of cascading creation/deletion in audits.
async fn org_audit_snapshot(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
) -> Result<(Uuid, Value), AppError> {
    let (tenant_id, mut snapshot) = org_configuration_snapshot(tx, id).await?;
    let (
        members,
        roles,
        assignments,
        applications,
        menus,
        subtree_orgs,
        subtree_members,
        subtree_roles,
    ): (i64, i64, i64, i64, i64, i64, i64, i64) = sqlx::query_as(
        "WITH RECURSIVE subtree(id) AS (SELECT id FROM organizations WHERE id=$1 \
         UNION ALL SELECT o.id FROM organizations o JOIN subtree s ON o.parent_id=s.id) \
         SELECT (SELECT count(*) FROM memberships WHERE organization_id=$1), \
         (SELECT count(*) FROM roles WHERE organization_id=$1), \
         (SELECT count(*) FROM membership_roles WHERE organization_id=$1), \
         (SELECT count(*) FROM organization_applications WHERE organization_id=$1), \
         (SELECT count(*) FROM organization_menus WHERE organization_id=$1), \
         (SELECT count(*) FROM subtree), \
         (SELECT count(*) FROM memberships WHERE organization_id IN (SELECT id FROM subtree)), \
         (SELECT count(*) FROM roles WHERE organization_id IN (SELECT id FROM subtree))",
    )
    .bind(id)
    .fetch_one(&mut **tx)
    .await?;
    let authorization: String = sqlx::query_scalar(
        "SELECT jsonb_build_array( \
         (SELECT COALESCE(jsonb_agg(application_id ORDER BY application_id),'[]'::jsonb) FROM organization_applications WHERE organization_id=$1), \
         (SELECT COALESCE(jsonb_agg(menu_id ORDER BY menu_id),'[]'::jsonb) FROM organization_menus WHERE organization_id=$1), \
         (SELECT COALESCE(jsonb_agg(jsonb_build_array(rm.role_id,rm.menu_id) ORDER BY rm.role_id,rm.menu_id),'[]'::jsonb) \
          FROM role_menus rm JOIN roles r ON r.id=rm.role_id WHERE r.organization_id=$1))::text",
    ).bind(id).fetch_one(&mut **tx).await?;
    snapshot["memberCount"] = json!(members);
    snapshot["roleCount"] = json!(roles);
    snapshot["roleAssignmentCount"] = json!(assignments);
    snapshot["applicationCount"] = json!(applications);
    snapshot["menuCount"] = json!(menus);
    snapshot["subtreeOrganizationCount"] = json!(subtree_orgs);
    snapshot["subtreeMemberCount"] = json!(subtree_members);
    snapshot["subtreeRoleCount"] = json!(subtree_roles);
    snapshot["authorizationHash"] = json!(crate::util::hash::sha256_hex(&authorization));
    Ok((tenant_id, snapshot))
}

fn org_authorization_summary(snapshot: Value) -> Value {
    json!({
        "id": snapshot["id"], "tenantId": snapshot["tenantId"], "name": snapshot["name"],
        "applicationCount": snapshot["applicationCount"], "menuCount": snapshot["menuCount"],
        "authorizationHash": snapshot["authorizationHash"],
    })
}

fn org_json(r: &OrgRow) -> Value {
    json!({
        "id": r.id, "tenantId": r.tenant_id, "parentId": r.parent_id, "name": r.name, "code": r.code,
        "isRoot": r.parent_id.is_none(),
        "organizationType": r.organization_type,
        "contactName": r.contact_name, "contactPhone": r.contact_phone, "contactEmail": r.contact_email,
        "sortOrder": r.sort_order, "description": r.description, "status": r.status,
        "expiresAt": r.expires_at,
        "province": r.province, "city": r.city, "district": r.district,
        "township": r.township, "village": r.village, "address": r.address,
        "longitude": r.longitude, "latitude": r.latitude,
    })
}

/// 批量读取实际生效状态，包含租户和完整祖先链；不受管理树的子树裁剪影响。
async fn effective_organization_fields(
    pool: &sqlx::PgPool,
    ids: &[Uuid],
) -> Result<HashMap<Uuid, Value>, AppError> {
    type EffectiveRow = (
        Uuid,
        String,
        Option<DateTime<Utc>>,
        Option<String>,
        Option<String>,
    );
    let rows: Vec<EffectiveRow> = sqlx::query_as(
        "WITH RECURSIVE chain AS ( \
         SELECT o.id AS target_id,o.id,o.parent_id,o.name,o.status,o.expires_at,0 AS depth \
         FROM organizations o WHERE o.id=ANY($1) \
         UNION ALL SELECT c.target_id,p.id,p.parent_id,p.name,p.status,p.expires_at,c.depth+1 \
         FROM chain c JOIN organizations p ON p.id=c.parent_id) \
         SELECT target.id, \
         CASE WHEN t.status='ENABLED' AND (t.expires_at IS NULL OR t.expires_at>now()) \
           AND bool_and(c.status='ENABLED' AND (c.expires_at IS NULL OR c.expires_at>now())) \
           THEN 'ENABLED' ELSE 'DISABLED' END, \
         LEAST(t.expires_at,min(c.expires_at)), \
         CASE WHEN t.status<>'ENABLED' THEN '所属租户已停用' \
           WHEN t.expires_at<=now() THEN '所属租户已到期' \
           ELSE (array_agg((CASE WHEN c.depth=0 THEN '当前组织' ELSE '上级组织' END) \
             ||(CASE WHEN c.status<>'ENABLED' THEN '已停用' ELSE '已到期' END) ORDER BY c.depth) \
             FILTER (WHERE c.status<>'ENABLED' OR c.expires_at<=now()))[1] END, \
         parent.organization_type \
         FROM chain c JOIN organizations target ON target.id=c.target_id \
         JOIN tenants t ON t.id=target.tenant_id \
         LEFT JOIN organizations parent ON parent.id=target.parent_id \
         GROUP BY target.id,t.id,parent.organization_type",
    )
    .bind(ids)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, status, expires_at, reason, parent_type)| {
            (
                id,
                json!({"effectiveStatus":status,"effectiveExpiresAt":expires_at,
            "blockedReason":reason,"parentOrganizationType":parent_type}),
            )
        })
        .collect())
}

fn append_effective_fields(value: &mut Value, fields: Option<&Value>) {
    if let (Some(target), Some(source)) = (value.as_object_mut(), fields.and_then(Value::as_object))
    {
        target.extend(
            source
                .iter()
                .map(|(key, value)| (key.clone(), value.clone())),
        );
    }
}

/// 与数据库防环触发器共用租户锁，避免创建子组织与父组织类型修改同时通过校验。
async fn lock_organization_structure(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    tenant_id: Uuid,
) -> Result<(), AppError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text,0))")
        .bind(tenant_id.to_string())
        .execute(&mut **tx)
        .await?;
    Ok(())
}

async fn validate_creation_structure_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    tenant_id: Uuid,
    parent_id: Option<Uuid>,
    organization_type: &str,
) -> Result<(), AppError> {
    let parent_type: Option<String> = if let Some(parent_id) = parent_id {
        Some(
            sqlx::query_scalar(
                "SELECT organization_type FROM organizations WHERE id=$1 AND tenant_id=$2",
            )
            .bind(parent_id)
            .bind(tenant_id)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or_else(|| AppError::not_found("父组织不存在"))?,
        )
    } else {
        None
    };
    organization_rules::validate_parent_child(parent_type.as_deref(), organization_type)
        .map_err(AppError::bad_request)
}

/// 三态可空字段反序列化: 键缺省 → None(不更新); 显式 null → Some(None)(清除置空); 有值 → Some(Some(v))
fn double_option<'de, T, D>(de: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Deserialize::deserialize(de).map(Some)
}

/// DB 层兜底: 根组织唯一索引 uq_org_root_per_tenant 冲突 → 友好 409 (并发窗口下 check-then-insert 竞态由唯一索引封死)
fn map_root_unique_violation(e: sqlx::Error) -> AppError {
    if let sqlx::Error::Database(ref db) = e {
        if db.code().as_deref() == Some("23505")
            && db.constraint() == Some("uq_org_root_per_tenant")
        {
            return AppError::conflict("该租户已存在根组织, 每个租户只能有一个根组织");
        }
    }
    e.into()
}

/// GET /api/organizations/tree?tenantId=
/// 节点额外携带 departmentCount / userCount 统计 (架构图视图使用)
async fn tree_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(query): Query<TreeQuery>,
) -> Result<Json<Value>, AppError> {
    match query.purpose.as_deref() {
        None | Some("management") => {}
        Some("business") => {}
        _ => return Err(AppError::bad_request("不支持的组织树用途")),
    }
    let permissions = state.context_permissions(&user).await?;
    let can_manage = permissions.contains("system:organization");
    if ![
        "system:organization",
        "system:department",
        "system:authorization",
        "system:user",
        "system:user:write",
        "system:customer",
        "system:customer:write",
        "system:role",
        "system:role:assign",
    ]
    .iter()
    .any(|permission| permissions.contains(*permission))
    {
        return Err(AppError::forbidden("当前用户没有组织目录访问权限"));
    }
    let tenant_id: Uuid = query
        .tenant_id
        .parse_uuid7()
        .map_err(|_| AppError::bad_request("tenantId 格式错误"))?;
    state.ensure_tenant_scope(&user, tenant_id, "租户").await?;
    let business = query.purpose.as_deref() == Some("business");
    if business && !can_manage {
        return Err(AppError::forbidden("业务组织树需要组织查询功能权限"));
    }
    if business && tenant_id != user.tenant_id {
        return Err(AppError::forbidden("业务组织树必须使用当前身份所属租户"));
    }
    let scope = state.scoped_org_ids(&user).await?;
    let (data_filter, business_flags, business_proof) = if business {
        let (mut tx, filter) =
            crate::membership_lifecycle::access::organization_tree_read(&state, &user).await?;
        let sql = crate::permission_evaluation::organization_scope_sql(&filter, "o")?;
        let rows = sqlx::query(&format!(
            "SELECT o.id, o.tenant_id, o.parent_id, o.name, COALESCE(o.code,'') AS code, o.organization_type, \
             o.contact_name, o.contact_phone, o.contact_email, o.sort_order, COALESCE(o.description,'') AS description, \
             o.status, o.expires_at, o.province, o.city, o.district, o.township, o.village, o.address, \
             o.longitude, o.latitude, o.selectable, o.structural_only \
             FROM ({sql}) o ORDER BY o.sort_order, o.created_at"
        ))
        .fetch_all(&mut *tx)
        .await?;
        let (mut org_rows, mut flags): (Vec<OrgRow>, Vec<(bool, bool)>) = (Vec::new(), Vec::new());
        for row in rows {
            org_rows.push(OrgRow {
                id: row.try_get("id")?,
                tenant_id: row.try_get("tenant_id")?,
                parent_id: row.try_get("parent_id")?,
                name: row.try_get("name")?,
                code: row.try_get("code")?,
                organization_type: row.try_get("organization_type")?,
                contact_name: row.try_get("contact_name")?,
                contact_phone: row.try_get("contact_phone")?,
                contact_email: row.try_get("contact_email")?,
                sort_order: row.try_get("sort_order")?,
                description: row.try_get("description")?,
                status: row.try_get("status")?,
                expires_at: row.try_get("expires_at")?,
                province: row.try_get("province")?,
                city: row.try_get("city")?,
                district: row.try_get("district")?,
                township: row.try_get("township")?,
                village: row.try_get("village")?,
                address: row.try_get("address")?,
                longitude: row.try_get("longitude")?,
                latitude: row.try_get("latitude")?,
            });
            flags.push((row.try_get("selectable")?, row.try_get("structural_only")?));
        }
        tx.commit().await?;
        (org_rows, flags, Some(filter))
    } else {
        let rows: Vec<OrgRow> = sqlx::query_as(&format!(
            "{ORG_SELECT} FROM organizations o WHERE o.tenant_id = $1 \
             AND ($2::uuid[] IS NULL OR o.id = ANY($2)) ORDER BY o.sort_order, o.created_at"
        ))
        .bind(tenant_id)
        .bind(scope.as_deref())
        .fetch_all(&state.pool)
        .await?;
        (rows, Vec::new(), None)
    };

    // userCount is the number of associated accounts, matching tenant/monitor
    // totals. Employee/customer rows count as separate member relations only
    // in memberCount audit fields, never as two people or employee eligibility.
    let org_ids: Vec<Uuid> = data_filter.iter().map(|r| r.id).collect();
    let effective_ids = if business {
        org_ids
            .iter()
            .zip(&business_flags)
            .filter_map(|(id, (selectable, _))| selectable.then_some(*id))
            .collect::<Vec<_>>()
    } else {
        org_ids.clone()
    };
    let effective = effective_organization_fields(&state.pool, &effective_ids).await?;
    let mut dept_counts: HashMap<Uuid, i64> = HashMap::new();
    let mut member_counts: HashMap<Uuid, i64> = HashMap::new();
    if can_manage && !business && !org_ids.is_empty() {
        let dept_rows: Vec<(Uuid, i64)> =
            sqlx::query_as("SELECT organization_id, COUNT(*) FROM departments WHERE organization_id = ANY($1) GROUP BY organization_id")
                .bind(&org_ids)
                .fetch_all(&state.pool)
                .await?;
        dept_counts = dept_rows.into_iter().collect();
        let member_rows: Vec<(Uuid, i64)> =
            sqlx::query_as("SELECT organization_id, COUNT(DISTINCT user_id) FROM memberships WHERE organization_id = ANY($1) GROUP BY organization_id")
                .bind(&org_ids)
                .fetch_all(&state.pool)
                .await?;
        member_counts = member_rows.into_iter().collect();
    }

    let items: Vec<Value> = data_filter
        .iter()
        .enumerate()
        .map(|(index, r)| {
            let (selectable, structural) = business_flags.get(index).copied().unwrap_or((false, true));
            let mut v = if business && structural {
                // 结构节点仅用于连接可选节点，不暴露联系方式、业务资料或统计。
                json!({"id":r.id,"tenantId":r.tenant_id,"parentId":r.parent_id,"name":r.name})
            } else if can_manage { org_json(r) } else {
                json!({"id":r.id,"tenantId":r.tenant_id,"parentId":r.parent_id,"isRoot":r.parent_id.is_none(),
                    "name":r.name,"code":r.code,"organizationType":r.organization_type,
                    "status":r.status,"expiresAt":r.expires_at})
            };
            if !business || !structural { append_effective_fields(&mut v, effective.get(&r.id)); }
            if business {
                v["selectable"] = json!(selectable);
                v["structuralOnly"] = json!(structural);
            }
            if scope.is_some() && r.id == user.org_id {
                v["parentId"] = Value::Null;
                if business {
                    // 当前组织之外的上级不属于业务目录，也不暴露其类型。
                    if let Some(object) = v.as_object_mut() { object.remove("parentOrganizationType"); }
                }
            }
            if can_manage && (!business || !structural) {
                v["departmentCount"] = json!(dept_counts.get(&r.id).copied().unwrap_or(0));
                v["userCount"] = json!(member_counts.get(&r.id).copied().unwrap_or(0));
            }
            v
        })
        .collect();
    // 附加字段及树形组装完成后再复核，不能在权限变化后返回旧范围。
    if let Some(proof) = business_proof {
        crate::permission_evaluation::revalidate(&state, &proof).await?;
    }
    Ok(Json(Value::Array(tree::build_tree(items))))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OrgBody {
    #[serde(flatten)]
    contact: Contact,
    tenant_id: String,
    #[serde(default)]
    parent_id: Option<String>,
    name: String,
    #[serde(default = "default_organization_type")]
    organization_type: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    sort_order: i32,
    #[serde(default)]
    description: String,
    #[serde(default)]
    province: String,
    #[serde(default)]
    city: String,
    #[serde(default)]
    district: String,
    #[serde(default)]
    township: String,
    #[serde(default)]
    village: String,
    #[serde(default)]
    address: String,
    #[serde(default)]
    longitude: Option<f64>,
    #[serde(default)]
    latitude: Option<f64>,
    /// 过期时间: 缺省/null = 永久
    #[serde(default)]
    expires_at: Option<DateTime<Utc>>,
}

fn default_organization_type() -> String {
    "COMPANY".to_string()
}

fn validate_organization_type(organization_type: &str) -> Result<(), AppError> {
    if [
        "COMPANY",
        "SUBSIDIARY",
        "BRANCH",
        "STORE",
        "PUBLIC_INSTITUTION",
        "GOVERNMENT",
        "OTHER",
    ]
    .contains(&organization_type)
    {
        Ok(())
    } else {
        Err(AppError::bad_request(
            "组织类型仅支持公司、子公司、分公司、门店、事业单位、政府或其他",
        ))
    }
}

async fn parse_parent(
    pool: &sqlx::PgPool,
    tenant_id: Uuid,
    parent: &Option<String>,
) -> Result<Option<Uuid>, AppError> {
    match parent {
        None => Ok(None),
        Some(p) if p.trim().is_empty() => Ok(None),
        Some(p) => {
            let pid: Uuid = p
                .parse_uuid7()
                .map_err(|_| AppError::bad_request("parentId 格式错误"))?;
            let (parent_tenant,): (Uuid,) =
                sqlx::query_as("SELECT tenant_id FROM organizations WHERE id = $1")
                    .bind(pid)
                    .fetch_optional(pool)
                    .await?
                    .ok_or_else(|| AppError::not_found("父组织不存在"))?;
            if parent_tenant != tenant_id {
                return Err(AppError::not_found("父组织不存在"));
            }
            Ok(Some(pid))
        }
    }
}

/// POST /api/organizations
async fn create(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    ApiJson(mut body): ApiJson<OrgBody>,
) -> Result<Json<Value>, AppError> {
    RequirePermission("system:organization")
        .check(&state, &user)
        .await?;
    validate_organization_type(&body.organization_type)?;
    body.contact = std::mem::take(&mut body.contact).normalized();
    body.contact.validate(true)?;
    let existing_org_scope = state.scoped_org_ids(&user).await?;
    let allow_existing_global = existing_org_scope.is_none();
    let tenant_id: Uuid = body
        .tenant_id
        .parse_uuid7()
        .map_err(|_| AppError::bad_request("tenantId 格式错误"))?;
    // 非平台租户只能在本租户下建组织
    state.ensure_tenant_scope(&user, tenant_id, "租户").await?;
    let tenant_exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM tenants WHERE id = $1)")
            .bind(tenant_id)
            .fetch_one(&state.pool)
            .await?;
    if !tenant_exists {
        return Err(AppError::bad_request("所属租户不存在"));
    }
    let parent_id = parse_parent(&state.pool, tenant_id, &body.parent_id).await?;
    if let Some(parent) = parent_id {
        state.ensure_org_scope(&user, parent, "父组织").await?;
    } else if !allow_existing_global {
        let current_is_root: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM organizations WHERE id=$1 AND tenant_id=$2 AND parent_id IS NULL)",
        ).bind(user.org_id).bind(tenant_id).fetch_one(&state.pool).await?;
        if !current_is_root {
            return Err(AppError::bad_request("请在当前组织或下级组织下创建组织"));
        }
    }
    let parent_type: Option<String> = match parent_id {
        Some(parent) => Some(
            sqlx::query_scalar("SELECT organization_type FROM organizations WHERE id=$1")
                .bind(parent)
                .fetch_one(&state.pool)
                .await?,
        ),
        None => None,
    };
    organization_rules::validate_parent_child(parent_type.as_deref(), &body.organization_type)
        .map_err(AppError::bad_request)?;
    // 根组织唯一: 每个租户仅允许一个 parent_id IS NULL 的组织 (应用层前置校验, DB 唯一索引兜底)
    if parent_id.is_none() {
        let root_exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM organizations WHERE tenant_id = $1 AND parent_id IS NULL)",
        )
        .bind(tenant_id)
        .fetch_one(&state.pool)
        .await?;
        if root_exists {
            return Err(AppError::conflict(
                "该租户已存在根组织, 每个租户只能有一个根组织",
            ));
        }
    }
    let name = body.name.trim().to_string();
    if name.is_empty() {
        return Err(AppError::bad_request("组织名称不能为空"));
    }
    validate_coordinates(body.longitude, body.latitude)?;
    let organization_id = crate::util::uuid7::new_uuid();
    let remote = if state.config.identity_remote_enabled {
        Some(
            onboarding::prepare_remote_contact(
                &state,
                &headers,
                &user,
                &body.contact,
                &organization_creation_requirements(tenant_id, parent_id),
                json!({"kind":"ONBOARDING_ORGANIZATION_CREATE","entityId":organization_id,
                "organizationId":organization_id,"body":organization_body_json(&body)}),
            )
            .await?,
        )
    } else {
        None
    };
    persist_organization_creation(
        &state,
        &headers,
        &user,
        OrganizationCreation {
            body,
            tenant_id,
            parent_id,
            organization_id,
            existing_org_scope,
            remote,
        },
    )
    .await
}

struct OrganizationCreation {
    body: OrgBody,
    tenant_id: Uuid,
    parent_id: Option<Uuid>,
    organization_id: Uuid,
    existing_org_scope: Option<Vec<Uuid>>,
    remote: Option<onboarding::RemoteContact>,
}

fn organization_creation_requirements(
    tenant_id: Uuid,
    parent_id: Option<Uuid>,
) -> onboarding::RemoteRequirements {
    onboarding::RemoteRequirements {
        permission: "system:organization",
        initializing: false,
        scope: onboarding::RemoteScope::OrganizationCreation {
            tenant_id,
            parent_id,
        },
    }
}

fn organization_body_json(body: &OrgBody) -> Value {
    json!({"tenantId":body.tenant_id,"parentId":body.parent_id,"name":body.name,"code":body.code,
        "organizationType":body.organization_type,"sortOrder":body.sort_order,"description":body.description,
        "province":body.province,"city":body.city,"district":body.district,"township":body.township,
        "village":body.village,"address":body.address,"longitude":body.longitude,"latitude":body.latitude,
        "expiresAt":body.expires_at,"contactName":body.contact.contact_name,
        "contactPhone":body.contact.contact_phone,"contactEmail":body.contact.contact_email})
}

async fn persist_organization_creation(
    state: &AppState,
    headers: &HeaderMap,
    user: &CurrentUser,
    creation: OrganizationCreation,
) -> Result<Json<Value>, AppError> {
    let OrganizationCreation {
        body,
        tenant_id,
        parent_id,
        organization_id,
        existing_org_scope,
        mut remote,
    } = creation;
    let operation = remote.as_ref().and_then(|remote| remote.operation_id);
    let result = async {
    let name = body.name.trim().to_owned();
    let contact = &body.contact;
    let mut tx = state.pool.begin().await?;
    if !contact.is_empty() {
        onboarding::require_managed_administrator_authority(&mut tx, user).await?;
    }
    lock_organization_structure(&mut tx, tenant_id).await?;
    validate_creation_structure_in_tx(&mut tx, tenant_id, parent_id, &body.organization_type).await?;
    if let Some(remote) = remote.as_ref() {
        onboarding::lock_operation_in_tx(&mut tx, remote).await?;
        let scope = onboarding::require_remote_authority_in_tx(&mut tx, user, &organization_creation_requirements(tenant_id, parent_id)).await?;
        onboarding::confirm_remote_contact_in_tx(&mut tx, contact, scope.as_deref(), remote).await?;
    }
    let row: OrgRow = sqlx::query_as(
        "INSERT INTO organizations (tenant_id, parent_id, name, code, sort_order, description, expires_at, \
         province, city, district, township, village, address, longitude, latitude, organization_type, contact_name, contact_phone, contact_email, id) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20) \
         RETURNING id, tenant_id, parent_id, name, COALESCE(code,'') AS code, organization_type, contact_name, contact_phone, contact_email, sort_order, \
         COALESCE(description,'') AS description, status, expires_at, province, city, district, township, village, address, longitude, latitude",
    )
    .bind(tenant_id)
    .bind(parent_id)
    .bind(&name)
    .bind(&body.code)
    .bind(body.sort_order)
    .bind(&body.description)
    .bind(body.expires_at)
    .bind(body.province.trim())
    .bind(body.city.trim())
    .bind(body.district.trim())
    .bind(body.township.trim())
    .bind(body.village.trim())
    .bind(body.address.trim())
    .bind(body.longitude)
    .bind(body.latitude)
    .bind(&body.organization_type)
    .bind(&contact.contact_name)
    .bind(&contact.contact_phone)
    .bind(&contact.contact_email)
    .bind(organization_id).fetch_one(&mut *tx)
    .await
    .map_err(map_root_unique_violation)?;
    onboarding::initialize_organization(&mut tx, tenant_id, row.id, parent_id, user).await?;
    let role_code = if parent_id.is_none() {
        "tenant_admin"
    } else {
        "org_admin"
    };
    let administrator = if let Some(remote) = remote.as_mut() {
        if let Some(account) = remote.account.take() {
            Some(onboarding::attach_contact_administrator(&mut tx, &state.config, tenant_id, row.id, role_code, account).await?)
        } else { None }
    } else { onboarding::provision_contact_administrator(
        &mut tx,
        (&state.config, state.accounts.as_ref()),
        tenant_id,
        row.id,
        contact,
        role_code,
        existing_org_scope.as_deref(),
    )
    .await? };
    let ip = audit::client_ip(headers);
    let ua = audit::ua_of(headers);
    let (_, mut after) = org_audit_snapshot(&mut tx, row.id).await?;
    if let Some(administrator) = &administrator {
        after["administratorUserId"] = json!(administrator.user_id);
        after["administratorCreated"] = json!(administrator.created);
    }
    let detail = audit::change_detail("organization", row.id, Value::Null, after);
    audit::write_in_tx(
        &mut tx,
        audit::AuditInfo {
            user_id: Some(user.user_id),
            username: &user.username,
            tenant_id: Some(tenant_id),
            organization_id: Some(row.id),
            action: "CREATE_ORGANIZATION",
            detail: &detail,
            ip: &ip,
            user_agent: &ua,
        },
    )
    .await?;
    if !contact.is_empty() {
        onboarding::require_managed_administrator_authority(&mut tx, user).await?;
    }
    onboarding::complete_operation_in_tx(&mut tx, operation).await?;
    tx.commit().await?;
    state.invalidate_perm_cache();
    let mut response = org_json(&row);
    let effective = effective_organization_fields(&state.pool, &[row.id]).await?;
    append_effective_fields(&mut response, effective.get(&row.id));
    if let Some(administrator) = administrator {
        response["administrator"] =
            serde_json::to_value(administrator).map_err(anyhow::Error::from)?;
    }
    Ok(Json(response))
    }.await;
    result.map_err(|error| onboarding::followup_error(error, operation))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OrgUpdate {
    #[serde(flatten)]
    contact: ContactUpdate,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    organization_type: Option<String>,
    #[serde(default)]
    sort_order: Option<i32>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    province: Option<String>,
    #[serde(default)]
    city: Option<String>,
    #[serde(default)]
    district: Option<String>,
    #[serde(default)]
    township: Option<String>,
    #[serde(default)]
    village: Option<String>,
    #[serde(default)]
    address: Option<String>,
    #[serde(default, deserialize_with = "double_option")]
    longitude: Option<Option<f64>>,
    #[serde(default, deserialize_with = "double_option")]
    latitude: Option<Option<f64>>,
    /// 过期时间三态: 缺省不更新 / 显式 null 清除(永久) / 有值则设置
    /// (注: 本端点不支持修改 parent_id, 根组织归属仅由创建时决定)
    #[serde(default, deserialize_with = "double_option")]
    expires_at: Option<Option<DateTime<Utc>>>,
}

#[cfg(test)]
mod location_contract_tests {
    use super::{organization_body_json, validate_organization_type, OrgBody, OrgUpdate};
    use serde_json::json;

    #[test]
    fn durable_organization_create_retains_parent_scope_and_contact() {
        let tenant = crate::util::uuid7::new_uuid();
        let parent = crate::util::uuid7::new_uuid();
        let body: OrgBody = serde_json::from_value(json!({
            "tenantId":tenant,"parentId":parent,"name":"恢复组织","code":"recover-org",
            "organizationType":"BRANCH","sortOrder":7,"description":"待恢复",
            "province":"甲省","city":"乙市","district":"丙区","township":"丁镇","village":"戊村",
            "address":"一路1号","longitude":120.5,"latitude":30.5,"expiresAt":"2030-01-01T00:00:00Z",
            "contactName":"联系人","contactPhone":"13800000000","contactEmail":"admin@example.test",
        })).unwrap();
        let saved = organization_body_json(&body);
        let recovered: OrgBody = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!(organization_body_json(&recovered), saved);
        assert_eq!(recovered.parent_id, Some(parent.to_string()));
        assert_eq!(recovered.contact.contact_email, "admin@example.test");
        assert!(saved.get("password").is_none());
        assert!(saved.get("initialPassword").is_none());
    }

    #[test]
    fn organization_creation_accepts_legacy_and_five_level_locations() {
        let mut payload = json!({
            "tenantId": "tenant-id", "name": "业务组织",
            "province": "浙江省", "city": "杭州市", "district": "西湖区",
        });
        let legacy: OrgBody = serde_json::from_value(payload.clone()).unwrap();
        assert_eq!(legacy.organization_type, "COMPANY");
        assert_eq!(
            (legacy.township.as_str(), legacy.village.as_str()),
            ("", "")
        );

        payload["township"] = json!("转塘街道");
        payload["village"] = json!("龙王沙社区");
        let full: OrgBody = serde_json::from_value(payload).unwrap();
        assert_eq!(full.township, "转塘街道");
        assert_eq!(full.village, "龙王沙社区");
    }

    #[test]
    fn organization_types_follow_the_contract() {
        for organization_type in [
            "COMPANY",
            "SUBSIDIARY",
            "BRANCH",
            "STORE",
            "PUBLIC_INSTITUTION",
            "GOVERNMENT",
            "OTHER",
        ] {
            assert!(validate_organization_type(organization_type).is_ok());
            let body: OrgBody = serde_json::from_value(json!({
                "tenantId": "tenant-id", "name": "业务组织", "organizationType": organization_type,
            }))
            .unwrap();
            assert_eq!(body.organization_type, organization_type);
        }
        for invalid in ["", "branch", "PERSONAL", "UNKNOWN"] {
            assert!(validate_organization_type(invalid).is_err());
        }
        let omitted: OrgUpdate = serde_json::from_value(json!({"name": "新名称"})).unwrap();
        assert_eq!(omitted.organization_type, None);
        let update: OrgUpdate =
            serde_json::from_value(json!({"organizationType": "BRANCH"})).unwrap();
        assert_eq!(update.organization_type.as_deref(), Some("BRANCH"));
    }

    #[test]
    fn organization_local_region_updates_distinguish_omission_from_clear() {
        let omitted: OrgUpdate = serde_json::from_value(json!({"name": "新名称"})).unwrap();
        assert_eq!(omitted.township, None);
        assert_eq!(omitted.village, None);
        let selected: OrgUpdate = serde_json::from_value(json!({
            "township": "转塘街道", "village": "龙王沙社区",
        }))
        .unwrap();
        assert_eq!(selected.township.as_deref(), Some("转塘街道"));
        assert_eq!(selected.village.as_deref(), Some("龙王沙社区"));
        let cleared: OrgUpdate =
            serde_json::from_value(json!({"township": "", "village": ""})).unwrap();
        assert_eq!(cleared.township.as_deref(), Some(""));
        assert_eq!(cleared.village.as_deref(), Some(""));
    }
}

/// PUT /api/organizations/{id}
async fn update(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<OrgUpdate>,
) -> Result<Json<Value>, AppError> {
    RequirePermission("system:organization")
        .check(&state, &user)
        .await?;
    let id: Uuid = id
        .parse_uuid7()
        .map_err(|_| AppError::bad_request("ID 格式错误"))?;
    ensure_org_in_scope(&state, &user, id).await?;
    if let Some(name) = &body.name {
        if name.trim().is_empty() {
            return Err(AppError::bad_request("组织名称不能为空"));
        }
    }
    if let Some(organization_type) = &body.organization_type {
        validate_organization_type(organization_type)?;
    }
    let contact = body.contact.normalized()?;
    let mut tx = state.pool.begin().await?;
    let tenant_id: Uuid = sqlx::query_scalar("SELECT tenant_id FROM organizations WHERE id=$1")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::not_found("组织不存在"))?;
    lock_organization_structure(&mut tx, tenant_id).await?;
    let (_, before) = org_configuration_snapshot(&mut tx, id).await?;
    if let Some(next_type) = &body.organization_type {
        let (current_type, parent_type): (String, Option<String>) = sqlx::query_as(
            "SELECT o.organization_type,p.organization_type FROM organizations o \
             LEFT JOIN organizations p ON p.id=o.parent_id WHERE o.id=$1",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        let child_types: Vec<String> =
            sqlx::query_scalar("SELECT organization_type FROM organizations WHERE parent_id=$1")
                .bind(id)
                .fetch_all(&mut *tx)
                .await?;
        organization_rules::validate_type_change(
            &current_type,
            next_type,
            parent_type.as_deref(),
            &child_types,
        )
        .map_err(AppError::bad_request)?;
    }
    if body.expires_at.flatten().is_some() && is_platform_root_in_tx(&mut tx, id).await? {
        return Err(AppError::bad_request("平台根组织不允许设置过期时间"));
    }
    let current_coordinates: (Option<f64>, Option<f64>) =
        sqlx::query_as("SELECT longitude, latitude FROM organizations WHERE id = $1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
    validate_coordinates(
        body.longitude.unwrap_or(current_coordinates.0),
        body.latitude.unwrap_or(current_coordinates.1),
    )?;
    let row: OrgRow = sqlx::query_as(
        "UPDATE organizations SET name = COALESCE($2, name), code = COALESCE($3, code), \
         sort_order = COALESCE($4, sort_order), description = COALESCE($5, description), \
         expires_at = CASE WHEN $6 THEN $7::timestamptz ELSE expires_at END, \
         province = COALESCE($8, province), city = COALESCE($9, city), district = COALESCE($10, district), \
         township = COALESCE($11, township), village = COALESCE($12, village), address = COALESCE($13, address), \
         longitude = CASE WHEN $14 THEN $15::double precision ELSE longitude END, \
         latitude = CASE WHEN $16 THEN $17::double precision ELSE latitude END, \
         organization_type = COALESCE($18, organization_type), contact_name = COALESCE($19, contact_name), \
         contact_phone = COALESCE($20, contact_phone), contact_email = COALESCE($21, contact_email), updated_at = now() \
         WHERE id = $1 \
         RETURNING id, tenant_id, parent_id, name, COALESCE(code,'') AS code, organization_type, contact_name, contact_phone, contact_email, sort_order, \
         COALESCE(description,'') AS description, status, expires_at, province, city, district, township, village, address, longitude, latitude",
    )
    .bind(id)
    .bind(&body.name)
    .bind(&body.code)
    .bind(body.sort_order)
    .bind(&body.description)
    .bind(body.expires_at.is_some())
    .bind(body.expires_at.flatten())
    .bind(body.province.as_deref().map(str::trim))
    .bind(body.city.as_deref().map(str::trim))
    .bind(body.district.as_deref().map(str::trim))
    .bind(body.township.as_deref().map(str::trim))
    .bind(body.village.as_deref().map(str::trim))
    .bind(body.address.as_deref().map(str::trim))
    .bind(body.longitude.is_some())
    .bind(body.longitude.flatten())
    .bind(body.latitude.is_some())
    .bind(body.latitude.flatten())
    .bind(&body.organization_type)
    .bind(&contact.contact_name)
    .bind(&contact.contact_phone)
    .bind(&contact.contact_email)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::not_found("组织不存在"))?;
    let ip = audit::client_ip(&headers);
    let ua = audit::ua_of(&headers);
    let (_, after) = org_configuration_snapshot(&mut tx, id).await?;
    if before != after {
        let detail = audit::change_detail("organization", id, before, after);
        audit::write_in_tx(
            &mut tx,
            audit::AuditInfo {
                user_id: Some(user.user_id),
                username: &user.username,
                tenant_id: Some(row.tenant_id),
                organization_id: Some(id),
                action: "UPDATE_ORGANIZATION",
                detail: &detail,
                ip: &ip,
                user_agent: &ua,
            },
        )
        .await?;
    }
    tx.commit().await?;
    state.invalidate_perm_cache();
    let mut response = org_json(&row);
    let effective = effective_organization_fields(&state.pool, &[row.id]).await?;
    append_effective_fields(&mut response, effective.get(&row.id));
    Ok(Json(response))
}

/// 删除预检只返回当前管理范围内的影响数量，不改变组织或业务数据。
async fn deletion_preview(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, AppError> {
    RequirePermission("system:organization")
        .check(&state, &user)
        .await?;
    let id = id
        .parse_uuid7()
        .map_err(|_| AppError::bad_request("ID 格式错误"))?;
    ensure_org_in_scope(&state, &user, id).await?;
    let row: Option<(String, bool, i64, i64, i64, i64)> = sqlx::query_as(
        "WITH RECURSIVE subtree AS (SELECT id FROM organizations WHERE id=$1 \
         UNION ALL SELECT o.id FROM organizations o JOIN subtree s ON o.parent_id=s.id) \
         SELECT o.name,(o.parent_id IS NULL AND t.is_platform), \
         (SELECT count(*) FROM subtree), \
         (SELECT count(*) FROM memberships WHERE organization_id IN (SELECT id FROM subtree)), \
         (SELECT count(*) FROM roles WHERE organization_id IN (SELECT id FROM subtree)), \
         (SELECT count(*) FROM departments WHERE organization_id IN (SELECT id FROM subtree)) \
         FROM organizations o JOIN tenants t ON t.id=o.tenant_id WHERE o.id=$1",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?;
    let (name, protected, organizations, members, roles, departments) =
        row.ok_or_else(|| AppError::not_found("组织不存在"))?;
    Ok(Json(json!({"id":id,"name":name,"canDelete":!protected,
        "blockedReason":if protected { Some("平台根组织不允许删除") } else { None },
        "organizationCount":organizations,"memberCount":members,"roleCount":roles,"departmentCount":departments})))
}

/// DELETE /api/organizations/{id} — 级联子组织/部门/成员/授权/角色
async fn delete(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, AppError> {
    RequirePermission("system:organization")
        .check(&state, &user)
        .await?;
    let id: Uuid = id
        .parse_uuid7()
        .map_err(|_| AppError::bad_request("ID 格式错误"))?;
    ensure_org_in_scope(&state, &user, id).await?;
    let mut tx = state.pool.begin().await?;
    sqlx::query("SELECT id FROM organizations WHERE id=$1 FOR UPDATE")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if is_platform_root_in_tx(&mut tx, id).await? {
        return Err(AppError::bad_request("平台根组织不允许删除"));
    }
    let (target_tenant, before) = org_audit_snapshot(&mut tx, id).await?;
    let ip = audit::client_ip(&headers);
    let ua = audit::ua_of(&headers);
    let detail = audit::change_detail("organization", id, before, Value::Null);
    // The insert must see the target to preserve organization_name on deletion.
    audit::write_in_tx(
        &mut tx,
        audit::AuditInfo {
            user_id: Some(user.user_id),
            username: &user.username,
            tenant_id: Some(target_tenant),
            organization_id: Some(id),
            action: "DELETE_ORGANIZATION",
            detail: &detail,
            ip: &ip,
            user_agent: &ua,
        },
    )
    .await?;
    // These composite NO ACTION checks must see the completed graph cascade,
    // after the paired single-column CASCADE FKs remove children and roles.
    sqlx::query("SET CONSTRAINTS fk_organizations_parent_same_tenant, fk_roles_organization_same_tenant DEFERRED")
        .execute(&mut *tx).await?;
    sqlx::query("DELETE FROM organizations WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("SET CONSTRAINTS fk_organizations_parent_same_tenant, fk_roles_organization_same_tenant IMMEDIATE")
        .execute(&mut *tx).await?;
    tx.commit().await?;
    state.invalidate_perm_cache();
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct StatusBody {
    status: String,
}

/// PUT /api/organizations/{id}/status
async fn update_status(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<StatusBody>,
) -> Result<Json<Value>, AppError> {
    RequirePermission("system:organization")
        .check(&state, &user)
        .await?;
    if !["ENABLED", "DISABLED"].contains(&body.status.as_str()) {
        return Err(AppError::bad_request("状态仅支持 ENABLED / DISABLED"));
    }
    let id: Uuid = id
        .parse_uuid7()
        .map_err(|_| AppError::bad_request("ID 格式错误"))?;
    ensure_org_in_scope(&state, &user, id).await?;
    let mut tx = state.pool.begin().await?;
    let (target_tenant, before) = org_configuration_snapshot(&mut tx, id).await?;
    if body.status == "DISABLED" && is_platform_root_in_tx(&mut tx, id).await? {
        return Err(AppError::bad_request("平台根组织不允许停用"));
    }
    sqlx::query("UPDATE organizations SET status = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(&body.status)
        .execute(&mut *tx)
        .await?;
    let ip = audit::client_ip(&headers);
    let ua = audit::ua_of(&headers);
    let (_, after) = org_configuration_snapshot(&mut tx, id).await?;
    if before != after {
        let detail = audit::change_detail("organization", id, before, after);
        audit::write_in_tx(
            &mut tx,
            audit::AuditInfo {
                user_id: Some(user.user_id),
                username: &user.username,
                tenant_id: Some(target_tenant),
                organization_id: Some(id),
                action: "UPDATE_ORGANIZATION",
                detail: &detail,
                ip: &ip,
                user_agent: &ua,
            },
        )
        .await?;
    }
    tx.commit().await?;
    state.invalidate_perm_cache();
    Ok(Json(json!({"ok": true})))
}

// ===== 组织授权 =====

async fn load_org_tenant(pool: &sqlx::PgPool, org_id: Uuid) -> Result<Uuid, AppError> {
    let row: Option<(Uuid,)> = sqlx::query_as("SELECT tenant_id FROM organizations WHERE id = $1")
        .bind(org_id)
        .fetch_optional(pool)
        .await?;
    row.map(|(t,)| t)
        .ok_or_else(|| AppError::not_found("组织不存在"))
}

/// 当前组织子树的目标组织隔离校验。
async fn ensure_org_in_scope(
    state: &AppState,
    user: &CurrentUser,
    org_id: Uuid,
) -> Result<(), AppError> {
    state.ensure_org_scope(user, org_id, "组织").await
}

/// GET /api/organizations/{id}/authorizations — 仅展示租户已授权范围
async fn get_authorizations(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, AppError> {
    RequirePermission("system:authorization")
        .check(&state, &user)
        .await?;
    let org_id: Uuid = id
        .parse_uuid7()
        .map_err(|_| AppError::bad_request("ID 格式错误"))?;
    ensure_org_in_scope(&state, &user, org_id).await?;
    let mut tx = state.pool.begin().await?;
    let options =
        crate::grant_policy::organization_options_in_tx(&mut tx, &user, org_id, false).await?;
    tx.commit().await?;
    Ok(Json(options))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuthzBody {
    #[serde(default)]
    applications: Vec<AuthzItemApp>,
    #[serde(default)]
    menus: Vec<AuthzItemMenu>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuthzItemApp {
    application_id: String,
    authorized: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuthzItemMenu {
    menu_id: String,
    authorized: bool,
}

/// PUT /api/organizations/{id}/authorizations — 写入校验 ⊆ 租户授权; 取消时级联清理本组织角色菜单
async fn put_authorizations(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<AuthzBody>,
) -> Result<Json<Value>, AppError> {
    RequirePermission("system:authorization")
        .check(&state, &user)
        .await?;
    let org_id: Uuid = id
        .parse_uuid7()
        .map_err(|_| AppError::bad_request("ID 格式错误"))?;
    ensure_org_in_scope(&state, &user, org_id).await?;
    let tenant_id = load_org_tenant(&state.pool, org_id).await?;

    let app_ids: Vec<Uuid> = body
        .applications
        .iter()
        .map(|i| i.application_id.parse_uuid7())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| AppError::bad_request("applicationId 格式错误"))?;
    let menu_ids: Vec<Uuid> = body
        .menus
        .iter()
        .map(|i| i.menu_id.parse_uuid7())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| AppError::bad_request("menuId 格式错误"))?;

    let mut tx = state.pool.begin().await?;
    // Tenant revocation and this grant edit take the same parent-then-child
    // locks; recheck the parent's allowed sets only after acquiring them.
    sqlx::query("SELECT id FROM tenants WHERE id=$1 FOR NO KEY UPDATE")
        .bind(tenant_id)
        .execute(&mut *tx)
        .await?;
    let (_, before) = org_audit_snapshot(&mut tx, org_id).await?;
    let before = org_authorization_summary(before);
    let granted_apps: Vec<Uuid> = body
        .applications
        .iter()
        .zip(&app_ids)
        .filter(|(item, _)| item.authorized)
        .map(|(_, id)| *id)
        .collect();
    let granted_menus: Vec<Uuid> = body
        .menus
        .iter()
        .zip(&menu_ids)
        .filter(|(item, _)| item.authorized)
        .map(|(_, id)| *id)
        .collect();
    crate::grant_policy::validate_organization_grants_in_tx(
        &mut tx,
        &user,
        org_id,
        &granted_apps,
        &granted_menus,
    )
    .await?;

    // 校验: 应用/菜单必须已在租户授权范围内
    if !app_ids.is_empty() {
        let n: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM tenant_applications WHERE tenant_id = $1 AND application_id = ANY($2)",
        )
        .bind(tenant_id)
        .bind(&app_ids)
        .fetch_one(&mut *tx)
        .await?;
        if n != app_ids.len() as i64 {
            return Err(AppError::bad_request("应用超出租户授权范围"));
        }
    }
    if !menu_ids.is_empty() {
        let n: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM tenant_menus WHERE tenant_id = $1 AND menu_id = ANY($2)",
        )
        .bind(tenant_id)
        .bind(&menu_ids)
        .fetch_one(&mut *tx)
        .await?;
        if n != menu_ids.len() as i64 {
            return Err(AppError::bad_request("菜单超出租户授权范围"));
        }
    }

    for (item, app) in body.applications.iter().zip(app_ids.iter()) {
        if item.authorized {
            sqlx::query("INSERT INTO organization_applications (organization_id, application_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
                .bind(org_id)
                .bind(app)
                .execute(&mut *tx)
                .await?;
        } else {
            // 取消应用: 清理本组织菜单授权 + 本组织角色的该应用菜单
            sqlx::query(
                "DELETE FROM organization_menus om USING menus m \
                 WHERE om.organization_id = $1 AND om.menu_id = m.id AND m.application_id = $2",
            )
            .bind(org_id)
            .bind(app)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "DELETE FROM role_menus rm USING roles r, menus m \
                 WHERE rm.role_id = r.id AND r.organization_id = $1 AND rm.menu_id = m.id AND m.application_id = $2",
            )
            .bind(org_id)
            .bind(app)
            .execute(&mut *tx)
            .await?;
            sqlx::query("DELETE FROM organization_applications WHERE organization_id = $1 AND application_id = $2")
                .bind(org_id)
                .bind(app)
                .execute(&mut *tx)
                .await?;
        }
    }
    for (item, menu) in body.menus.iter().zip(menu_ids.iter()) {
        if item.authorized {
            sqlx::query("INSERT INTO organization_menus (organization_id, menu_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
                .bind(org_id)
                .bind(menu)
                .execute(&mut *tx)
                .await?;
        } else {
            // 取消菜单: 清理本组织角色的该菜单
            sqlx::query(
                "DELETE FROM role_menus rm USING roles r WHERE rm.role_id = r.id AND r.organization_id = $1 AND rm.menu_id = $2",
            )
            .bind(org_id)
            .bind(menu)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "DELETE FROM organization_menus WHERE organization_id = $1 AND menu_id = $2",
            )
            .bind(org_id)
            .bind(menu)
            .execute(&mut *tx)
            .await?;
        }
    }
    // 兜底对账: 组织菜单 ⊆ 组织应用 ∩ 租户菜单; 角色菜单 ⊆ 组织菜单 (仅本组织角色)
    sqlx::query(
        "DELETE FROM organization_menus om USING menus m \
         WHERE om.organization_id = $1 AND om.menu_id = m.id \
         AND NOT EXISTS (SELECT 1 FROM organization_applications oa WHERE oa.organization_id = $1 AND oa.application_id = m.application_id)",
    )
    .bind(org_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM role_menus rm USING roles r WHERE rm.role_id = r.id AND r.organization_id = $1 \
         AND NOT EXISTS (SELECT 1 FROM organization_menus om WHERE om.organization_id = $1 AND om.menu_id = rm.menu_id)",
    )
    .bind(org_id)
    .execute(&mut *tx)
    .await?;
    crate::grant_policy::reconcile_tenant_in_tx(&mut tx, tenant_id).await?;
    onboarding::sync_org_admin(&mut tx, org_id).await?;
    crate::grant_policy::require_organization_manager_in_tx(&mut tx, &user, org_id).await?;
    let ip = audit::client_ip(&headers);
    let ua = audit::ua_of(&headers);
    let (_, after) = org_audit_snapshot(&mut tx, org_id).await?;
    let after = org_authorization_summary(after);
    if before != after {
        let detail = audit::change_detail("organization", org_id, before, after);
        audit::write_in_tx(
            &mut tx,
            audit::AuditInfo {
                user_id: Some(user.user_id),
                username: &user.username,
                tenant_id: Some(tenant_id),
                organization_id: Some(org_id),
                action: "ORG_AUTH",
                detail: &detail,
                ip: &ip,
                user_agent: &ua,
            },
        )
        .await?;
    }
    tx.commit().await?;
    state.invalidate_perm_cache();
    Ok(Json(json!({"ok": true})))
}

async fn initialize_administrator(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, AppError> {
    RequirePermission("system:organization")
        .check(&state, &user)
        .await?;
    RequirePermission("system:user:write")
        .check(&state, &user)
        .await?;
    RequirePermission("system:role")
        .check(&state, &user)
        .await?;
    RequirePermission("system:role:assign")
        .check(&state, &user)
        .await?;
    let id: Uuid = id
        .parse_uuid7()
        .map_err(|_| AppError::bad_request("ID 格式错误"))?;
    ensure_org_in_scope(&state, &user, id).await?;
    let existing_org_scope = state.scoped_org_ids(&user).await?;
    if state.config.identity_remote_enabled {
        return initialize_remote_administrator(&state, &headers, &user, id).await;
    }
    let mut tx = state.pool.begin().await?;
    let (_, before) = org_audit_snapshot(&mut tx, id).await?;
    let (tenant_id, parent_id, contact_name, contact_phone, contact_email): (Uuid, Option<Uuid>, String, String, String) = sqlx::query_as(
        "SELECT tenant_id,parent_id,contact_name,contact_phone,contact_email FROM organizations WHERE id=$1 FOR NO KEY UPDATE",
    ).bind(id).fetch_optional(&mut *tx).await?.ok_or_else(|| AppError::not_found("组织不存在"))?;
    let org_id = id;
    let role_code = if parent_id.is_none() {
        "tenant_admin"
    } else {
        "org_admin"
    };
    let contact = Contact {
        contact_name,
        contact_phone,
        contact_email,
    }
    .normalized();
    let administrator = onboarding::initialize_existing_administrator(
        &mut tx,
        onboarding::AdministratorAuthority {
            actor: &user,
            passwords: (&state.config, state.accounts.as_ref()),
        },
        tenant_id,
        org_id,
        &contact,
        role_code,
        existing_org_scope.as_deref(),
    )
    .await?;
    if !administrator.already_initialized {
        let ip = audit::client_ip(&headers);
        let ua = audit::ua_of(&headers);
        let (_, mut after) = org_audit_snapshot(&mut tx, id).await?;
        after["administratorUserId"] = json!(administrator.user_id);
        after["administratorCreated"] = json!(administrator.created);
        let detail = audit::change_detail("organization", id, before, after);
        audit::write_in_tx(
            &mut tx,
            audit::AuditInfo {
                user_id: Some(user.user_id),
                username: &user.username,
                tenant_id: Some(tenant_id),
                organization_id: Some(org_id),
                action: "INITIALIZE_ADMINISTRATOR",
                detail: &detail,
                ip: &ip,
                user_agent: &ua,
            },
        )
        .await?;
    }
    tx.commit().await?;
    state.invalidate_perm_cache();
    Ok(Json(json!({"administrator": administrator})))
}

async fn organization_initialization_contact(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
) -> Result<(Uuid, Option<Uuid>, Contact), AppError> {
    let (tenant_id, parent_id, contact_name, contact_phone, contact_email): (Uuid, Option<Uuid>, String, String, String) = sqlx::query_as(
        "SELECT tenant_id,parent_id,contact_name,contact_phone,contact_email FROM organizations WHERE id=$1 FOR NO KEY UPDATE",
    ).bind(id).fetch_optional(&mut **tx).await?.ok_or_else(|| AppError::not_found("组织不存在"))?;
    Ok((
        tenant_id,
        parent_id,
        Contact {
            contact_name,
            contact_phone,
            contact_email,
        }
        .normalized(),
    ))
}

fn organization_initialization_requirements(
    tenant_id: Uuid,
    organization_id: Uuid,
) -> onboarding::RemoteRequirements {
    onboarding::RemoteRequirements {
        permission: "system:organization",
        initializing: true,
        scope: onboarding::RemoteScope::ExistingOrganization {
            tenant_id,
            organization_id,
        },
    }
}

async fn initialize_remote_administrator(
    state: &AppState,
    headers: &HeaderMap,
    user: &CurrentUser,
    id: Uuid,
) -> Result<Json<Value>, AppError> {
    let mut tx = state.pool.begin().await?;
    let (tenant_id, parent_id, contact) = organization_initialization_contact(&mut tx, id).await?;
    onboarding::require_remote_authority_in_tx(
        &mut tx,
        user,
        &organization_initialization_requirements(tenant_id, id),
    )
    .await?;
    let role_code = if parent_id.is_none() {
        "tenant_admin"
    } else {
        "org_admin"
    };
    if let Some(administrator) = onboarding::existing_administrator(&mut tx, id, role_code).await? {
        tx.commit().await?;
        return Ok(Json(json!({"administrator":administrator})));
    }
    tx.commit().await?;
    if contact.is_empty() {
        return Err(AppError::bad_request(
            "请先保存联系人姓名，并至少填写电话或 Email",
        ));
    }
    let remote = onboarding::prepare_remote_contact(state, headers, user, &contact,
        &organization_initialization_requirements(tenant_id, id), json!({
            "kind":"ONBOARDING_ORGANIZATION_INITIALIZE","entityId":id,"organizationId":id,
            "tenantId":tenant_id,"parentId":parent_id,
            "contact":{"contactName":contact.contact_name,"contactPhone":contact.contact_phone,"contactEmail":contact.contact_email},
        })).await?;
    persist_organization_initialization(
        state,
        headers,
        user,
        OrganizationInitialization {
            id,
            tenant_id,
            parent_id,
            contact,
            remote,
        },
    )
    .await
}

struct OrganizationInitialization {
    id: Uuid,
    tenant_id: Uuid,
    parent_id: Option<Uuid>,
    contact: Contact,
    remote: onboarding::RemoteContact,
}

async fn persist_organization_initialization(
    state: &AppState,
    headers: &HeaderMap,
    user: &CurrentUser,
    initialization: OrganizationInitialization,
) -> Result<Json<Value>, AppError> {
    let OrganizationInitialization {
        id,
        tenant_id,
        parent_id,
        contact,
        mut remote,
    } = initialization;
    let operation = remote.operation_id;
    let result = async {
        let mut tx = state.pool.begin().await?;
        onboarding::lock_operation_in_tx(&mut tx, &remote).await?;
        let scope = onboarding::require_remote_authority_in_tx(
            &mut tx,
            user,
            &organization_initialization_requirements(tenant_id, id),
        )
        .await?;
        let (_, before) = org_audit_snapshot(&mut tx, id).await?;
        let (current_tenant, current_parent, current_contact) =
            organization_initialization_contact(&mut tx, id).await?;
        if current_tenant != tenant_id
            || current_parent != parent_id
            || !onboarding::same_contact(&contact, &current_contact)
        {
            return Err(AppError::conflict("组织或联系人已变更，请维护原账号操作"));
        }
        let role_code = if parent_id.is_none() {
            "tenant_admin"
        } else {
            "org_admin"
        };
        if onboarding::existing_administrator(&mut tx, id, role_code)
            .await?
            .is_some()
        {
            return Err(AppError::conflict("该组织已有管理员，请在用户管理中维护"));
        }
        onboarding::confirm_remote_contact_in_tx(&mut tx, &contact, scope.as_deref(), &remote)
            .await?;
        onboarding::ensure_administrator_role(&mut tx, tenant_id, id, &contact, role_code).await?;
        let account = remote
            .account
            .take()
            .ok_or_else(|| AppError::bad_request("联系人信息不完整"))?;
        let administrator_role: Uuid =
            sqlx::query_scalar("SELECT id FROM roles WHERE organization_id=$1 AND code=$2")
                .bind(id)
                .bind(role_code)
                .fetch_one(&mut *tx)
                .await?;
        crate::membership_lifecycle::access::require_role_assignment_in_tx(
            &mut tx,
            user,
            account.user_id,
            &[administrator_role],
        )
        .await?;
        let administrator = onboarding::attach_contact_administrator(
            &mut tx,
            &state.config,
            tenant_id,
            id,
            role_code,
            account,
        )
        .await?;
        let (_, mut after) = org_audit_snapshot(&mut tx, id).await?;
        after["administratorUserId"] = json!(administrator.user_id);
        after["administratorCreated"] = json!(administrator.created);
        let detail = audit::change_detail("organization", id, before, after);
        audit::write_in_tx(
            &mut tx,
            audit::AuditInfo {
                user_id: Some(user.user_id),
                username: &user.username,
                tenant_id: Some(tenant_id),
                organization_id: Some(id),
                action: "INITIALIZE_ADMINISTRATOR",
                detail: &detail,
                ip: &audit::client_ip(headers),
                user_agent: &audit::ua_of(headers),
            },
        )
        .await?;
        onboarding::complete_operation_in_tx(&mut tx, operation).await?;
        tx.commit().await?;
        state.invalidate_perm_cache();
        Ok(Json(json!({"administrator":administrator})))
    }
    .await;
    result.map_err(|error| onboarding::followup_error(error, operation))
}

async fn get_account_operation(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(operation): Path<String>,
) -> Result<Json<Value>, AppError> {
    RequirePermission("system:organization")
        .check(&state, &user)
        .await?;
    let operation = operation
        .parse_uuid7()
        .map_err(|_| AppError::bad_request("操作编号格式错误"))?;
    let pending =
        onboarding::load_operation(&state, &user, operation, "ONBOARDING_ORGANIZATION_").await?;
    require_operation_scope(&state, &user, &pending).await?;
    Ok(Json(
        json!({"operationId":operation,"state":pending.state,"entityId":pending.followup["entityId"],
        "organizationId":pending.followup["organizationId"],"receiptConfirmed":pending.receipt.is_some()}),
    ))
}

async fn require_operation_scope(
    state: &AppState,
    user: &CurrentUser,
    pending: &onboarding::PendingOnboarding,
) -> Result<(), AppError> {
    let requirements = match pending.followup["kind"].as_str() {
        Some("ONBOARDING_ORGANIZATION_CREATE") => {
            let body: OrgBody = serde_json::from_value(pending.followup["body"].clone())
                .map_err(|_| AppError::Unavailable)?;
            let tenant_id = body
                .tenant_id
                .parse_uuid7()
                .map_err(|_| AppError::Unavailable)?;
            let parent_id = match body.parent_id.as_deref() {
                Some(parent) if !parent.trim().is_empty() => {
                    Some(parent.parse_uuid7().map_err(|_| AppError::Unavailable)?)
                }
                _ => None,
            };
            organization_creation_requirements(tenant_id, parent_id)
        }
        Some("ONBOARDING_ORGANIZATION_INITIALIZE") => organization_initialization_requirements(
            onboarding::followup_uuid(&pending.followup, "tenantId")?,
            onboarding::followup_uuid(&pending.followup, "entityId")?,
        ),
        _ => return Err(AppError::not_found("账号操作不存在")),
    };
    let mut tx = state.pool.begin().await?;
    onboarding::require_remote_authority_in_tx(&mut tx, user, &requirements).await?;
    tx.commit().await?;
    Ok(())
}

async fn recover_account_operation(
    State(state): State<AppState>,
    headers: HeaderMap,
    user: CurrentUser,
    Path(operation): Path<String>,
) -> Result<Json<Value>, AppError> {
    RequirePermission("system:organization")
        .check(&state, &user)
        .await?;
    let operation = operation
        .parse_uuid7()
        .map_err(|_| AppError::bad_request("操作编号格式错误"))?;
    let pending =
        onboarding::load_operation(&state, &user, operation, "ONBOARDING_ORGANIZATION_").await?;
    require_operation_scope(&state, &user, &pending).await?;
    if pending.state == "COMPLETED" {
        return Ok(Json(json!({"operationId":operation,"state":"COMPLETED"})));
    }
    let id = onboarding::followup_uuid(&pending.followup, "entityId")?;
    match pending.followup["kind"].as_str() {
        Some("ONBOARDING_ORGANIZATION_CREATE") => {
            let body: OrgBody = serde_json::from_value(pending.followup["body"].clone())
                .map_err(|_| AppError::Unavailable)?;
            let tenant_id = body
                .tenant_id
                .parse_uuid7()
                .map_err(|_| AppError::Unavailable)?;
            let parent_id = match body.parent_id.as_deref() {
                Some(parent) if !parent.trim().is_empty() => {
                    Some(parent.parse_uuid7().map_err(|_| AppError::Unavailable)?)
                }
                _ => None,
            };
            let existing_org_scope = state.scoped_org_ids(&user).await?;
            let remote = onboarding::recover_contact(&state, &pending).await?;
            persist_organization_creation(
                &state,
                &headers,
                &user,
                OrganizationCreation {
                    body,
                    tenant_id,
                    parent_id,
                    organization_id: id,
                    existing_org_scope,
                    remote: Some(remote),
                },
            )
            .await
        }
        Some("ONBOARDING_ORGANIZATION_INITIALIZE") => {
            let tenant_id = onboarding::followup_uuid(&pending.followup, "tenantId")?;
            let parent_id = match pending.followup["parentId"].as_str() {
                Some(value) => Some(value.parse_uuid7().map_err(|_| AppError::Unavailable)?),
                None => None,
            };
            let contact: Contact = serde_json::from_value(pending.followup["contact"].clone())
                .map_err(|_| AppError::Unavailable)?;
            let remote = onboarding::recover_contact(&state, &pending).await?;
            persist_organization_initialization(
                &state,
                &headers,
                &user,
                OrganizationInitialization {
                    id,
                    tenant_id,
                    parent_id,
                    contact,
                    remote,
                },
            )
            .await
        }
        _ => Err(AppError::not_found("账号操作不存在")),
    }
}
