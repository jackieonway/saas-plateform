use super::*;
use crate::extractors::ApiJson;
use axum::{
    extract::{DefaultBodyLimit, Path, Query, State},
    routing::{get, post},
    Json, Router,
};
use saas_platform_backend::membership_relations::plan::StrictValue;
pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/data-policies", get(list).post(create))
        .route("/api/data-policies/catalog", get(catalog))
        .route(
            "/api/data-policies/query-endpoints",
            axum::routing::put(super::query_registry::save)
                .post(super::platform_registry::create)
                .delete(super::platform_registry::delete),
        )
        .route(
            "/api/data-policies/query-endpoints/catalog",
            get(super::platform_registry::catalog),
        )
        .route(
            "/api/data-policies/query-endpoints/platform",
            axum::routing::put(super::platform_registry::update),
        )
        .route("/api/data-policies/{id}", get(detail))
        .route("/api/data-policies/{id}/draft", axum::routing::put(draft))
        .route("/api/data-policies/{id}/preview", post(publish_preview))
        .route("/api/data-policies/{id}/publish", post(publish))
        .route("/api/data-policies/{id}/status", axum::routing::put(status))
        .route("/api/data-policies/{id}/references", get(references))
        .route(
            "/api/positions/{id}/data-policies",
            get(position).put(links),
        )
        .layer(DefaultBodyLimit::max(1024 * 1024))
}
async fn catalog(
    State(state): State<AppState>,
    actor: CurrentUser,
    Query(query): Query<CatalogQuery>,
) -> Result<Json<Value>, AppError> {
    if !state.config.membership_relations_enabled {
        return Err(AppError::forbidden("策略候选接口尚未开放"));
    }
    let mut tx = store::begin(&state.pool).await?;
    let proof = authorization::require_employee_context_in_tx(&mut tx, &actor).await?;
    let menus = authorization::context_menu_rows_in_tx(&mut tx, &actor, None).await?;
    if !authorization::permissions_of(&menus).contains("system:data-policy:read") {
        return Err(AppError::forbidden("缺少公共策略读取权限"));
    }
    let platform =
        crate::membership_lifecycle::access::is_actual_platform_root_in_tx(&mut tx, &actor).await?;
    let Some(org) = query.organization_id else {
        let scopes = &state.config.data_grant_policy.management_scopes;
        let seeds: Vec<_> = scopes.iter().filter(|s| s.read).map(|s| json!({"tenant":s.tenant_id,"org":s.organization_id,"subtree":s.include_descendants})).collect();
        let organizations: Vec<Value> = sqlx::query_scalar(r#"
      WITH RECURSIVE allowed(id,tenant_id,subtree) AS (
        SELECT o.id,o.tenant_id,s.subtree FROM jsonb_to_recordset($1) s(tenant uuid,org uuid,subtree boolean)
        JOIN organizations o ON o.id=s.org AND o.tenant_id=s.tenant
        UNION ALL
        SELECT o.id,o.tenant_id,true FROM organizations o WHERE $2
        UNION SELECT o.id,o.tenant_id,true FROM organizations o JOIN allowed a ON a.id=o.parent_id AND a.tenant_id=o.tenant_id WHERE a.subtree
      ), visible AS (
        SELECT DISTINCT o.id,o.tenant_id,o.name FROM allowed a JOIN organizations o ON a.id=o.id
        JOIN tenants t ON t.id=o.tenant_id WHERE t.status='ENABLED' AND (t.expires_at IS NULL OR t.expires_at>clock_timestamp())
        AND org_chain_active(o.id) AND (org_chain_expires_at(o.id) IS NULL OR org_chain_expires_at(o.id)>clock_timestamp())
        AND ($2 OR (o.tenant_id=$3 AND EXISTS(WITH RECURSIVE chain AS (
            SELECT id,parent_id FROM organizations WHERE id=o.id UNION SELECT p.id,p.parent_id FROM organizations p JOIN chain c ON p.id=c.parent_id
        ) SELECT 1 FROM chain WHERE id=$4))) ORDER BY o.name,o.id LIMIT 1001
      ) SELECT jsonb_build_object('id',v.id,'tenantId',v.tenant_id,
        'tenantName',(SELECT name FROM tenants WHERE id=v.tenant_id),
        'parentId',(SELECT parent_id FROM organizations WHERE id=v.id),
        'organizationAncestors',(WITH RECURSIVE chain AS (
          SELECT id,parent_id,name,0 AS depth FROM organizations WHERE id=v.id
          UNION ALL SELECT p.id,p.parent_id,p.name,c.depth+1 FROM organizations p JOIN chain c ON p.id=c.parent_id WHERE p.tenant_id=v.tenant_id
        ) SELECT jsonb_agg(jsonb_build_object('id',id,'parentId',parent_id,'name',name) ORDER BY depth DESC) FROM chain),
        'name',v.name,'path',
        (WITH RECURSIVE chain AS (SELECT id,parent_id,name,0 AS depth FROM organizations WHERE id=v.id
         UNION ALL SELECT p.id,p.parent_id,p.name,c.depth+1 FROM organizations p JOIN chain c ON p.id=c.parent_id)
         SELECT string_agg(name,' / ' ORDER BY depth DESC) FROM chain)) FROM visible v ORDER BY v.name,v.id
    "#).bind(json!(seeds)).bind(platform).bind(actor.tenant_id).bind(actor.org_id).fetch_all(&mut *tx).await?;
        if organizations.len() > 1000 {
            return Err(AppError::bad_request("受管组织超过目录上限1000"));
        }

        if authorization::require_employee_context_in_tx(&mut tx, &actor).await? != proof
            || authorization::context_menu_rows_in_tx(&mut tx, &actor, None).await? != menus
        {
            return Err(AppError::conflict("目录读取期间身份或权限已变化"));
        }
        tx.commit().await?;
        return Ok(Json(json!({"organizations":organizations})));
    };
    let auth = authorize(
        &state,
        &mut tx,
        &actor,
        org,
        "system:data-policy:read",
        false,
    )
    .await?;
    let mut applications = Vec::new();
    for (id, code, name) in sqlx::query_as::<_, (Uuid, String, String)>(
        "SELECT id,code,name FROM applications WHERE status='ENABLED' ORDER BY sort_order,name,id",
    )
    .fetch_all(&mut *tx)
    .await?
    {
        let application_policy = state
            .config
            .data_grant_policy
            .applications
            .iter()
            .find(|application| application.application_id == id);
        let candidates = query_catalog::candidates(id, &code, application_policy);
        let mut resources = if code == "system" {
            native_resources()
        } else {
            application_policy
                .into_iter()
                .flat_map(|application| &application.capabilities)
                .map(|capability| {
                    json!({"resource":capability.resource,"action":capability.action,"conditions":["ORGANIZATION_RELATION"],"binding":"configured-capability"})
                })
                .collect::<Vec<_>>()
        };
        let mut menu_rows: Vec<Value> = sqlx::query_scalar(
            "SELECT jsonb_build_object('id',id,'parentId',parent_id,'name',title,'path',path,'type',type,'queries','[]'::jsonb) FROM menus WHERE application_id=$1 AND status='ENABLED' AND type IN ('DIR','MENU') ORDER BY sort_order,id LIMIT 1001"
        ).bind(id).fetch_all(&mut *tx).await?;
        if menu_rows.len() > 1000 {
            return Err(AppError::bad_request("应用菜单超过目录上限1000"));
        }
        let catalog_operations: Vec<Value> = sqlx::query_scalar(
            r#"SELECT jsonb_build_object(
                 'name',o.name,'method',e.method,'path',e.route_template,
                 'resource',c.resource,'action',c.action,'status',o.status,
                 'implementationReady',c.integration_status='READY',
                 'configurable',o.supports_data_permission,
                 'integrationStatus',c.integration_status
               ) FROM api_operations o
               JOIN api_endpoints e ON e.id=o.endpoint_id
               JOIN api_operation_data_capabilities c ON c.operation_id=o.id
               WHERE o.application_id=$1 AND o.supports_data_permission=true AND o.status='ENABLED'
               ORDER BY o.name,o.operation_code,o.id LIMIT 1001"#,
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
        if catalog_operations.len() > 1000 {
            return Err(AppError::bad_request("接口目录超过上限1000"));
        }
        for operation in catalog_operations {
            let resource = operation["resource"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let action = operation["action"].as_str().unwrap_or_default().to_owned();
            let menu_id: Option<Uuid> = sqlx::query_scalar(
                "SELECT primary_menu_id FROM api_operations WHERE application_id=$1 AND id=(SELECT operation_id FROM api_operation_data_capabilities WHERE application_id=$1 AND resource=$2 AND action=$3 ORDER BY version DESC LIMIT 1)",
            )
            .bind(id)
            .bind(&resource)
            .bind(&action)
            .fetch_optional(&mut *tx)
            .await?
            .flatten();
            let Some(menu_id) = menu_id else { continue };
            let Some(menu) = menu_rows
                .iter_mut()
                .find(|menu| menu["id"] == json!(menu_id))
            else {
                continue;
            };
            let default_menu_path = menu["path"].clone();
            menu["queries"]
                .as_array_mut()
                .expect("query array")
                .push(json!({
                    "name": operation["name"],
                    "method": operation["method"],
                    "path": operation["path"],
                    "resource": operation["resource"],
                    "action": operation["action"],
                    "conditions": ["ORGANIZATION_RELATION"],
                    "binding": "configured-capability",
                    "memberType": null,
                    "status": operation["status"],
                    "implemented": operation["implementationReady"],
                    "configurable": operation["configurable"],
                    "configurationDrift": false,
                    "orphaned": false,
                    "defaultMenuPath": default_menu_path,
                }));
            if let Some(resource) = resources.iter_mut().find(|resource| {
                resource["resource"] == json!(operation["resource"])
                    && resource["action"] == json!(operation["action"])
            }) {
                resource["menuName"] = menu["name"].clone();
                resource["menuId"] = menu["id"].clone();
            }
        }
        let registrations:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('menuId',menu_id,'name',name,'method',method,'path',path,'resource',resource,'action',action,'status',status) FROM data_query_endpoints WHERE application_id=$1 ORDER BY resource,action").bind(id).fetch_all(&mut *tx).await?;
        for candidate in &candidates {
            let registration = registrations.iter().find(|registration| {
                registration["resource"] == json!(candidate.resource)
                    && registration["action"] == json!(candidate.action)
            });
            let menu_id = registration
                .and_then(|registration| registration["menuId"].as_str())
                .and_then(|menu_id| {
                    menu_rows
                        .iter()
                        .find(|menu| menu["id"] == json!(menu_id))
                        .map(|menu| menu["id"].clone())
                })
                .or_else(|| {
                    menu_rows
                        .iter()
                        .find(|menu| {
                            menu["type"] == json!("MENU")
                                && menu["path"] == json!(candidate.menu_path)
                        })
                        .map(|menu| menu["id"].clone())
                });
            let Some(menu_id) = menu_id else {
                continue;
            };
            let Some(menu) = menu_rows.iter_mut().find(|menu| menu["id"] == menu_id) else {
                continue;
            };
            let drift = registration.is_some_and(|registration| {
                registration["method"] != json!(candidate.method)
                    || registration["path"] != json!(candidate.path)
            });
            let query = json!({
                "name": registration.and_then(|registration| registration["name"].as_str()).unwrap_or(candidate.name.as_str()),
                "method": candidate.method,
                "path": candidate.path,
                "resource": candidate.resource,
                "action": candidate.action,
                "conditions": candidate.conditions,
                "binding": candidate.binding,
                "memberType": candidate.member_type,
                "status": registration.and_then(|registration| registration["status"].as_str()).unwrap_or("ENABLED"),
                "implemented": candidate.implemented,
                "configurable": candidate.configurable,
                "configurationDrift": drift,
                "orphaned": false,
                "defaultMenuPath": candidate.menu_path,
            });
            menu["queries"]
                .as_array_mut()
                .expect("query array")
                .push(query);
            if let Some(resource) = resources.iter_mut().find(|resource| {
                resource["resource"] == json!(candidate.resource)
                    && resource["action"] == json!(candidate.action)
            }) {
                resource["menuName"] = menu["name"].clone();
                resource["menuId"] = menu["id"].clone();
            }
        }
        for registration in &registrations {
            let known = candidates.iter().any(|candidate| {
                candidate.resource == registration["resource"].as_str().unwrap_or_default()
                    && candidate.action == registration["action"].as_str().unwrap_or_default()
            });
            if known {
                continue;
            }
            let resource = registration["resource"].as_str().unwrap_or_default();
            let action = registration["action"].as_str().unwrap_or_default();
            let capability = state
                .config
                .data_grant_policy
                .applications
                .iter()
                .find(|application| application.application_id == id)
                .is_some_and(|application| {
                    application.capabilities.iter().any(|capability| {
                        capability.resource == resource && capability.action == action
                    })
                });
            let Some(menu) = menu_rows
                .iter_mut()
                .find(|menu| menu["id"] == registration["menuId"])
            else {
                continue;
            };
            let (binding, implemented, configurable, orphaned, drift) = if capability {
                ("external-projection", true, true, false, false)
            } else {
                ("orphaned", false, false, true, true)
            };
            menu["queries"].as_array_mut().expect("query array").push(json!({
                "name": registration["name"], "method": registration["method"], "path": registration["path"],
                "resource": registration["resource"], "action": registration["action"],
                "conditions": if capability { json!(["ORGANIZATION_RELATION"]) } else { json!([]) },
                "binding": binding, "memberType": null, "status": registration["status"],
                "implemented": implemented, "configurable": configurable, "configurationDrift": drift, "orphaned": orphaned,
                "defaultMenuPath": null,
            }));
        }
        applications.push(
            json!({"id":id,"code":code,"name":name,"resources":resources,"menus":menu_rows,
            "publishable":code == "system" || application_policy.is_some()}),
        );
    }

    let departments:Vec<Value>=sqlx::query_scalar(r#"
      SELECT jsonb_build_object('id',d.id,'name',d.name,'path',
        (WITH RECURSIVE chain AS (SELECT id,parent_id,name,0 AS depth FROM departments WHERE id=d.id
          UNION ALL SELECT p.id,p.parent_id,p.name,c.depth+1 FROM departments p JOIN chain c ON p.id=c.parent_id AND p.organization_id=$1)
          SELECT string_agg(name,' / ' ORDER BY depth DESC) FROM chain))
      FROM departments d WHERE d.organization_id=$1 AND department_chain_enabled(d.id) ORDER BY d.name,d.id LIMIT 1001
    "#).bind(org).fetch_all(&mut *tx).await?;
    if departments.len() > 1000 {
        return Err(AppError::bad_request("部门超过目录上限1000"));
    }
    let organization_options:Vec<Value>=sqlx::query_scalar(r#"
      WITH RECURSIVE tree AS (
        SELECT root.id,root.tenant_id,root.name,(WITH RECURSIVE chain AS (
          SELECT id,parent_id,name,0 AS depth FROM organizations WHERE id=root.id
          UNION ALL SELECT p.id,p.parent_id,p.name,c.depth+1 FROM organizations p JOIN chain c ON p.id=c.parent_id
        ) SELECT string_agg(name,' / ' ORDER BY depth DESC) FROM chain) AS path FROM organizations root WHERE root.id=$1
        UNION ALL SELECT o.id,o.tenant_id,o.name,t.path || ' / ' || o.name FROM organizations o JOIN tree t ON o.parent_id=t.id AND o.tenant_id=t.tenant_id
      ) SELECT jsonb_build_object('id',id,'name',name,'path',path) FROM tree WHERE org_chain_active(id) ORDER BY path,id LIMIT 1001
    "#).bind(org).fetch_all(&mut *tx).await?;
    if organization_options.len() > 1000 {
        return Err(AppError::bad_request("组织子树超过目录上限1000"));
    }
    let can_publish =
        write_capability(&state, &mut tx, &actor, org, "system:data-policy:publish").await?;
    if authorize(
        &state,
        &mut tx,
        &actor,
        org,
        "system:data-policy:read",
        false,
    )
    .await?
        != auth
    {
        return Err(AppError::conflict("目录读取期间管理范围已变化"));
    }
    tx.commit().await?;
    Ok(Json(
        json!({"organizationId":org,"applications":applications,"departments":departments,"organizationOptions":organization_options,"canPublish":can_publish}),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CatalogQuery {
    organization_id: Option<Uuid>,
}

async fn write_capability(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    actor: &CurrentUser,
    org: Uuid,
    permission: &str,
) -> Result<bool, AppError> {
    match authorize(state, tx, actor, org, permission, true).await {
        Ok(_) => Ok(true),
        Err(AppError::Forbidden(_) | AppError::OperationDenied) => Ok(false),
        Err(error) => Err(error),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct List {
    organization_id: Uuid,
    #[serde(default)]
    offset: i64,
}
async fn list(
    State(state): State<AppState>,
    actor: CurrentUser,
    Query(q): Query<List>,
) -> Result<Json<Value>, AppError> {
    options(&state, &actor, q.organization_id, "policies", q.offset)
        .await
        .map(Json)
}
pub(crate) async fn options(
    state: &AppState,
    actor: &CurrentUser,
    org: Uuid,
    kind: &str,
    offset: i64,
) -> Result<Value, AppError> {
    if !(0..=10000).contains(&offset) {
        return Err(AppError::bad_request("分页越界"));
    }
    let mut tx = store::begin(&state.pool).await?;
    let auth = authorize(state, &mut tx, actor, org, "system:data-policy:read", false).await?;
    let snapshot = store::snapshot(&mut tx, org).await?;
    let records = match kind {
        "policies" => snapshot["policies"]
            .as_array()
            .map(|rows| {
                rows.iter()
                    .skip(offset as usize)
                    .take(50)
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default(),
        "resources" => native_resources(),
        _ => return Err(AppError::bad_request("未知策略候选用途")),
    };
    let can_manage = authorize(state, &mut tx, actor, org, "system:data-policy:write", true)
        .await
        .is_ok();
    let result = json!({"target":{"organizationId":org},"version":store::version(&snapshot,&auth),"records":records,"total":snapshot["policies"].as_array().map(Vec::len),"offset":offset,"limits":{"pageSize":50,"maxPolicies":128},"capabilities":{"previewRequired":true,"runtimeActivated":true},"canManage":can_manage,"readOnlyReason":if can_manage{Value::Null}else{json!("缺少策略写入权限或平台根资格")}});
    tx.commit().await?;
    Ok(result)
}
async fn read(
    state: &AppState,
    actor: &CurrentUser,
    id: Uuid,
    position: bool,
) -> Result<Value, AppError> {
    let mut tx = store::begin(&state.pool).await?;
    let org = store::organization(&mut tx, id, position).await?;
    let auth = authorize(state, &mut tx, actor, org, "system:data-policy:read", false).await?;
    let snapshot = store::snapshot(&mut tx, org).await?;
    let references = store::impact(&mut tx, id, position).await?;
    let published: Value = if position {
        json!([])
    } else {
        sqlx::query_scalar("SELECT COALESCE(jsonb_agg(jsonb_build_object('version',r.version,'name',r.name,'code',r.code,'rules',(SELECT COALESCE(jsonb_agg(jsonb_build_object('resource',resource,'action',action,'allow',allow)),'[]'::jsonb) FROM data_policy_rules WHERE policy_id=r.policy_id AND version=r.version)) ORDER BY r.version),'[]'::jsonb) FROM (SELECT * FROM data_policy_revisions WHERE policy_id=$1 ORDER BY version DESC LIMIT 50) r").bind(id).fetch_one(&mut *tx).await?
    };
    let permission = if position {
        "system:position:data-policy"
    } else {
        "system:data-policy:write"
    };
    let can_manage = authorize(state, &mut tx, actor, org, permission, true)
        .await
        .is_ok();
    let result = json!({"targetId":id,"organizationId":org,"version":store::version(&snapshot,&auth),"snapshot":public_snapshot(&snapshot),"publishedRevisions":published,"references":references,"canManage":can_manage,"readOnlyReason":if can_manage{Value::Null}else{json!("当前身份只读")},"capabilities":{"runtimeActivated":true,"previewRequired":true},"limits":{"maxRules":128,"maxGroups":16,"maxConditions":16}});
    tx.commit().await?;
    Ok(result)
}
async fn detail(
    State(s): State<AppState>,
    a: CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, AppError> {
    read(&s, &a, id, false).await.map(Json)
}
async fn position(
    State(s): State<AppState>,
    a: CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, AppError> {
    read(&s, &a, id, true).await.map(Json)
}
async fn references(
    State(s): State<AppState>,
    a: CurrentUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, AppError> {
    read(&s, &a, id, false).await.map(Json)
}
macro_rules! mutation {
    ($name:ident,$kind:literal) => {
        async fn $name(
            State(s): State<AppState>,
            a: CurrentUser,
            Path(id): Path<Uuid>,
            headers: HeaderMap,
            ApiJson(raw): ApiJson<StrictValue>,
        ) -> Result<Json<Value>, AppError> {
            super::change(&s, &a, id, $kind, raw.0, false, &headers)
                .await
                .map(Json)
        }
    };
}
mutation!(draft, "draft");
mutation!(publish, "publish");
mutation!(status, "status");
mutation!(links, "links");
async fn publish_preview(
    State(s): State<AppState>,
    a: CurrentUser,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    ApiJson(raw): ApiJson<StrictValue>,
) -> Result<Json<Value>, AppError> {
    super::change(&s, &a, id, "publish", raw.0, true, &headers)
        .await
        .map(Json)
}
async fn create(
    State(s): State<AppState>,
    a: CurrentUser,
    headers: HeaderMap,
    ApiJson(raw): ApiJson<StrictValue>,
) -> Result<Json<Value>, AppError> {
    let org = raw.0["organizationId"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| AppError::bad_request("创建组织缺失"))?;
    super::change(&s, &a, org, "create", raw.0, false, &headers)
        .await
        .map(Json)
}
pub(crate) async fn preview(
    state: &AppState,
    actor: &CurrentUser,
    kind: &str,
    target: Uuid,
    raw: Value,
    headers: &HeaderMap,
) -> Result<Value, AppError> {
    super::change(state, actor, target, kind, raw, true, headers).await
}
pub(crate) async fn result(
    state: &AppState,
    actor: &CurrentUser,
    id: Uuid,
) -> Result<Value, AppError> {
    let mut tx = store::begin(&state.pool).await?;
    let (member,session,kind,target,result):(Uuid,Uuid,String,Uuid,Value)=sqlx::query_as("SELECT actor_membership_id,session_id,kind,target_id,result FROM data_policy_operations WHERE id=$1").bind(id).fetch_optional(&mut *tx).await?.ok_or_else(||AppError::not_found("策略原操作不存在"))?;
    let proof = authorization::require_employee_context_in_tx(&mut tx, actor).await?;
    if member != proof.membership_id || session != actor.session_id {
        return Err(AppError::not_found("原操作不属于当前身份"));
    }
    let org = if kind == "create" {
        target
    } else {
        store::organization(&mut tx, target, kind == "links").await?
    };
    let permission = match kind.as_str() {
        "links" => "system:position:data-policy",
        "publish" | "status" => "system:data-policy:publish",
        _ => "system:data-policy:write",
    };
    authorize(state, &mut tx, actor, org, permission, true).await?;
    tx.commit().await?;
    Ok(result)
}
