//! Department organization choices on an owned, migrated PostgreSQL database.
//! Run with `cargo test department_organization_choices -- --ignored --nocapture`.
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, ensure, Result};
use axum::body::{to_bytes, Body};
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use serde_json::{json, Value};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

use crate::config::Config;
use crate::routes;
use crate::util::jwt;

pub(crate) const SECRET: &str = "department-organizations-isolated-tests-only";

fn database_options() -> Result<PgConnectOptions> {
    let url = match std::env::var("TEST_DATABASE_URL") {
        Ok(url) if !url.trim().is_empty() => url,
        _ => {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".env.test");
            let entries = dotenvy::from_path_iter(path).map_err(|_| {
                anyhow!("configure TEST_DATABASE_URL or ignored root backend/.env.test")
            })?;
            let mut url = None;
            for entry in entries {
                let (key, value) = entry.map_err(|_| anyhow!("invalid test environment file"))?;
                if key == "TEST_DATABASE_URL" && !value.trim().is_empty() {
                    url = Some(value);
                }
            }
            url.ok_or_else(|| anyhow!("TEST_DATABASE_URL is missing"))?
        }
    };
    PgConnectOptions::from_str(&url)
        .map_err(|_| anyhow!("invalid test database connection configuration"))
}

pub(crate) struct Database {
    pub(crate) pool: PgPool,
    admin: PgPool,
    name: String,
}

impl Database {
    pub(crate) async fn create() -> Result<Self> {
        let options = database_options()?;
        let admin = PgPoolOptions::new()
            .max_connections(1)
            .acquire_timeout(Duration::from_secs(10))
            .connect_with(options.clone())
            .await
            .map_err(|_| anyhow!("test database administration connection failed"))?;
        let name = format!(
            "department_organizations_test_{}",
            crate::util::uuid7::new_uuid().simple()
        );
        sqlx::query(&format!("CREATE DATABASE \"{name}\""))
            .execute(&admin)
            .await
            .map_err(|_| anyhow!("creating isolated department test database failed"))?;
        let pool = match PgPoolOptions::new()
            .max_connections(5)
            .acquire_timeout(Duration::from_secs(10))
            .connect_with(options.database(&name))
            .await
        {
            Ok(pool) => pool,
            Err(_) => {
                let _ = sqlx::query(&format!("DROP DATABASE \"{name}\" WITH (FORCE)"))
                    .execute(&admin)
                    .await;
                return Err(anyhow!(
                    "isolated department test database connection failed"
                ));
            }
        };
        let database = Self { pool, admin, name };
        if !matches!(
            tokio::time::timeout(
                Duration::from_secs(30),
                sqlx::migrate!("./migrations").run(&database.pool),
            )
            .await,
            Ok(Ok(()))
        ) {
            database
                .finish(Err(anyhow!("isolated department test migrations failed")))
                .await?;
            return Err(anyhow!("isolated department test migrations failed"));
        }
        Ok(database)
    }

    pub(crate) async fn finish(self, result: Result<()>) -> Result<()> {
        ensure!(
            self.name.starts_with("department_organizations_test_")
                && self
                    .name
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '_'),
            "refusing cleanup outside the owned department test database"
        );
        let initially_closed = tokio::time::timeout(Duration::from_secs(5), self.pool.close())
            .await
            .is_ok();
        let removed = sqlx::query(&format!("DROP DATABASE \"{}\" WITH (FORCE)", self.name))
            .execute(&self.admin)
            .await
            .is_ok();
        let finally_closed = initially_closed
            || tokio::time::timeout(Duration::from_secs(5), self.pool.close())
                .await
                .is_ok();
        let _ = tokio::time::timeout(Duration::from_secs(5), self.admin.close()).await;
        eprintln!(
            "department organizations cleanup assertions_ok={} database_removed={} pool_closed={}",
            result.is_ok(),
            removed,
            finally_closed
        );
        result?;
        ensure!(
            removed && finally_closed,
            "isolated department test cleanup failed"
        );
        Ok(())
    }
}

pub(crate) async fn organization(
    pool: &PgPool,
    tenant: Uuid,
    parent: Option<Uuid>,
    name: &str,
) -> Result<Uuid> {
    Ok(sqlx::query_scalar(
        "INSERT INTO organizations(tenant_id,parent_id,name,code,id) VALUES($1,$2,$3,$3,$4) RETURNING id",
    )
    .bind(tenant)
    .bind(parent)
    .bind(name)
    .bind(crate::util::uuid7::new_uuid()).fetch_one(pool)
    .await?)
}

pub(crate) async fn user(pool: &PgPool, name: &str, org: Uuid, super_admin: bool) -> Result<Uuid> {
    let user: Uuid = sqlx::query_scalar(
        "INSERT INTO users(username,password_hash,is_super_admin,id) VALUES($1,'test-only',$2,$3) RETURNING id",
    )
    .bind(name)
    .bind(super_admin)
    .bind(crate::util::uuid7::new_uuid()).fetch_one(pool)
    .await?;
    sqlx::query("INSERT INTO memberships(user_id,organization_id,id) VALUES($1,$2,$3)")
        .bind(user)
        .bind(org)
        .bind(crate::util::uuid7::new_uuid())
        .execute(pool)
        .await?;
    Ok(user)
}

pub(crate) async fn session(pool: &PgPool, user: Uuid, tenant: Uuid, org: Uuid) -> Result<String> {
    crate::sso_test_fixture::token(pool, user, tenant, org, SECRET).await
}

fn signed_session_id(token: &str) -> Result<Uuid> {
    jwt::verify(token, SECRET)?
        .sid
        .as_deref()
        .and_then(|value| crate::util::uuid7::parse_uuid(value).ok())
        .ok_or_else(|| anyhow!("fixture session is missing its bound session ID"))
}

pub(crate) async fn get(
    app: &Router,
    token: &str,
    path: &str,
    expected: StatusCode,
) -> Result<Value> {
    call(app, token, Method::GET, path, None, expected).await
}

pub(crate) async fn call(
    app: &Router,
    token: &str,
    method: Method,
    path: &str,
    payload: Option<Value>,
    expected: StatusCode,
) -> Result<Value> {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(payload.map_or_else(Body::empty, |value| Body::from(value.to_string())))?;
    let response = tokio::time::timeout(Duration::from_secs(30), app.clone().oneshot(request))
        .await
        .map_err(|_| anyhow!("department organization request timed out"))??;
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await?;
    let body: Value = if status == StatusCode::NOT_FOUND && bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)?
    };
    ensure!(
        status == expected,
        "{path} returned {status}, expected {expected}: {body}"
    );
    Ok(body)
}

#[tokio::test]
#[ignore = "creates and drops an isolated PostgreSQL database using TEST_DATABASE_URL"]
async fn department_organization_choices() -> Result<()> {
    let database = Database::create().await?;
    let pool = &database.pool;
    let result = async {
        let tenant: Uuid = sqlx::query_scalar(
            "INSERT INTO tenants(name,code,status,id) VALUES('部门组织测试','department-tenant','DISABLED',$1) RETURNING id",
        ).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        let other_tenant: Uuid = sqlx::query_scalar(
            "INSERT INTO tenants(name,code,status,id) VALUES('其他租户','other-tenant','DISABLED',$1) RETURNING id",
        ).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        let root = organization(pool, tenant, None, "ancestor").await?;
        sqlx::query("UPDATE tenants SET status='ENABLED' WHERE id=$1").bind(tenant).execute(pool).await?;
        let current = organization(pool, tenant, Some(root), "current").await?;
        let child = organization(pool, tenant, Some(current), "child").await?;
        let leaf = organization(pool, tenant, Some(child), "leaf").await?;
        let sibling = organization(pool, tenant, Some(root), "sibling").await?;
        let foreign = organization(pool, other_tenant, None, "foreign").await?;
        sqlx::query("UPDATE tenants SET status='ENABLED' WHERE id=$1").bind(other_tenant).execute(pool).await?;
        let manager = user(pool, "department-only-manager", current, false).await?;
        let denied = user(pool, "no-department-permission", current, false).await?;
        let super_admin = user(pool, "super-admin", current, true).await?;
        sqlx::query("INSERT INTO memberships(user_id,organization_id,id) VALUES($1,$2,$3)")
            .bind(manager).bind(leaf).bind(crate::util::uuid7::new_uuid()).execute(pool).await?;
        let app_id: Uuid = sqlx::query_scalar(
            "INSERT INTO applications(name,code,id) VALUES('系统管理','system',$1) RETURNING id",
        ).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        let menu: Uuid = sqlx::query_scalar(
            "INSERT INTO menus(application_id,title,permission,type,id) \
             VALUES($1,'部门管理','system:department','BUTTON',$2) RETURNING id",
        ).bind(app_id).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        let org_menu: Uuid = sqlx::query_scalar(
            "INSERT INTO menus(application_id,title,permission,type,id) \
             VALUES($1,'组织管理','system:organization','BUTTON',$2) RETURNING id",
        ).bind(app_id).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        let role: Uuid = sqlx::query_scalar(
            "INSERT INTO roles(tenant_id,organization_id,name,id) VALUES($1,$2,'部门管理员',$3) RETURNING id",
        ).bind(tenant).bind(current).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        sqlx::query("INSERT INTO tenant_applications(tenant_id,application_id) VALUES($1,$2)")
            .bind(tenant).bind(app_id).execute(pool).await?;
        sqlx::query("INSERT INTO tenant_menus(tenant_id,menu_id) VALUES($1,$2)")
            .bind(tenant).bind(menu).execute(pool).await?;
        sqlx::query("INSERT INTO tenant_menus(tenant_id,menu_id) VALUES($1,$2)")
            .bind(tenant).bind(org_menu).execute(pool).await?;
        sqlx::query("INSERT INTO tenant_applications(tenant_id,application_id) VALUES($1,$2)")
            .bind(other_tenant).bind(app_id).execute(pool).await?;
        sqlx::query("INSERT INTO tenant_menus(tenant_id,menu_id) VALUES($1,$2)")
            .bind(other_tenant).bind(menu).execute(pool).await?;
        sqlx::query("INSERT INTO tenant_menus(tenant_id,menu_id) VALUES($1,$2)")
            .bind(other_tenant).bind(org_menu).execute(pool).await?;
        for org in [root, current, child, leaf, foreign] {
            sqlx::query("INSERT INTO organization_applications(organization_id,application_id) VALUES($1,$2)")
                .bind(org).bind(app_id).execute(pool).await?;
            sqlx::query("INSERT INTO organization_menus(organization_id,menu_id) VALUES($1,$2)")
                .bind(org).bind(menu).execute(pool).await?;
            sqlx::query("INSERT INTO organization_menus(organization_id,menu_id) VALUES($1,$2)")
                .bind(org).bind(org_menu).execute(pool).await?;
        }
        sqlx::query("INSERT INTO role_menus(role_id,menu_id) VALUES($1,$2)")
            .bind(role).bind(menu).execute(pool).await?;
        sqlx::query("INSERT INTO membership_roles(id,membership_id,organization_id,tenant_id,role_id,valid_from) SELECT $1,id,organization_id,$2,$3,now()-interval '1 minute' FROM memberships WHERE user_id=$4 AND organization_id=$5 AND member_type='EMPLOYEE'")
            .bind(crate::util::uuid7::new_uuid()).bind(tenant).bind(role).bind(manager).bind(current).execute(pool).await?;
        let organization_role: Uuid = sqlx::query_scalar("INSERT INTO roles(tenant_id,organization_id,name,id) VALUES($1,$2,'组织管理员',$3) RETURNING id")
            .bind(tenant).bind(current).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        sqlx::query("INSERT INTO role_menus(role_id,menu_id) VALUES($1,$2)")
            .bind(organization_role).bind(org_menu).execute(pool).await?;
        sqlx::query("INSERT INTO role_menus(role_id,menu_id) VALUES($1,$2)")
            .bind(organization_role).bind(menu).execute(pool).await?;
        sqlx::query("INSERT INTO membership_roles(id,membership_id,organization_id,tenant_id,role_id,valid_from) SELECT $1,id,organization_id,$2,$3,now()-interval '1 minute' FROM memberships WHERE user_id=$4 AND organization_id=$5 AND member_type='EMPLOYEE'")
            .bind(crate::util::uuid7::new_uuid()).bind(tenant).bind(organization_role).bind(super_admin).bind(current).execute(pool).await?;
        let mut permissions = pool.begin().await?;
        crate::database::permissions::initialize_in_tx(&mut permissions).await?;
        permissions.commit().await?;
        let config = Config::from_values(&HashMap::from([
            ("APPLICATION_ENVIRONMENT".into(), "development".into()),
            ("DATABASE_URL".into(), "postgres://unused/department-organization-test".into()),
            ("JWT_SECRET".into(), SECRET.into()),
            ("DATA_GRANT_POLICY".into(), json!({"applications":[{"applicationId":app_id,"capabilities":[{"resource":"records","action":"read","scopes":["SELF","ORG","ORG_SUBTREE","TENANT"]}]}],"managementScopes":[]}).to_string()),
        ]))?;
        let state = crate::sso_test_fixture::state(pool.clone(), Arc::new(config));
        let app = routes::api_router().with_state(state.clone());
        let manager_token = session(pool, manager, tenant, current).await?;
        let denied_token = session(pool, denied, tenant, current).await?;
        let super_token = session(pool, super_admin, tenant, current).await?;

        get(&app, "", "/api/departments/organizations", StatusCode::UNAUTHORIZED).await?;
        get(&app, &denied_token, "/api/departments/organizations", StatusCode::FORBIDDEN).await?;
        let organization_directory = get(&app, &manager_token, &format!("/api/organizations/tree?tenantId={tenant}"), StatusCode::OK).await?;
        ensure!(organization_directory[0].get("contactPhone").is_none()
            && organization_directory[0].get("userCount").is_none(), "department selector received organization management details");
        let choices = get(&app, &manager_token, "/api/departments/organizations", StatusCode::OK).await?;
        ensure!(choices.as_array().is_some_and(|nodes| nodes.len() == 1), "expected current organization as the only root");
        ensure!(choices[0]["id"] == json!(current) && choices[0]["parentId"].is_null(), "nested current organization was not rooted");
        ensure!(choices[0]["name"] == "current" && choices[0]["code"] == "current"
            && choices[0]["status"] == "ENABLED" && choices[0]["tenantId"] == json!(tenant), "organization option fields differ");
        ensure!(choices[0]["children"][0]["id"] == json!(child)
            && choices[0]["children"][0]["parentId"] == json!(current)
            && choices[0]["children"][0]["children"][0]["id"] == json!(leaf), "descendant hierarchy was not retained");
        let encoded = choices.to_string();
        for excluded in [root, sibling, foreign, other_tenant] {
            ensure!(!encoded.contains(&excluded.to_string()), "organization selection leaked excluded scope {excluded}");
        }
        ensure!(choices[0].get("userCount").is_none() && choices[0].get("address").is_none(), "selector exposed organization management details");
        let super_choices = get(&app, &super_token,
            &format!("/api/departments/organizations?tenantId={other_tenant}&organizationId={foreign}"), StatusCode::OK).await?;
        ensure!(super_choices == choices, "client parameters expanded the selector scope");
        let current_user = crate::extractors::CurrentUser {
            user_id: super_admin, username: "super-admin".into(), real_name: String::new(),
            is_super_admin: true, tenant_id: tenant, org_id: current, session_id: signed_session_id(&super_token)?,
        };
        let scoped_ids = state.scoped_org_ids(&current_user).await?.ok_or_else(|| anyhow!("ordinary context was unbounded"))?;
        ensure!(scoped_ids.len()==3 && [current,child,leaf].iter().all(|org|scoped_ids.contains(org)), "organization helper included ancestors or siblings");
        let organization_tree = get(&app, &super_token, &format!("/api/organizations/tree?tenantId={tenant}"), StatusCode::OK).await?;
        ensure!(organization_tree[0]["id"]==json!(current) && organization_tree[0]["parentId"].is_null()
            && organization_tree[0]["children"][0]["children"][0]["id"]==json!(leaf), "organization tree did not root the selected subtree");
        for excluded in [root,sibling,foreign] {
            ensure!(!organization_tree.to_string().contains(&excluded.to_string()), "organization tree leaked {excluded}");
            get(&app, &super_token, &format!("/api/departments/tree?organizationId={excluded}"), StatusCode::NOT_FOUND).await?;
            call(&app, &super_token, Method::PUT, &format!("/api/organizations/{excluded}"), Some(json!({"name":"forbidden"})), StatusCode::NOT_FOUND).await?;
            call(&app, &super_token, Method::DELETE, &format!("/api/organizations/{excluded}"), None, StatusCode::NOT_FOUND).await?;
            call(&app, &super_token, Method::POST, "/api/organizations", Some(json!({"tenantId":tenant,"parentId":excluded,"name":"forbidden child"})), StatusCode::NOT_FOUND).await?;
            call(&app, &super_token, Method::POST, "/api/departments", Some(json!({"organizationId":excluded,"name":"forbidden department"})), StatusCode::NOT_FOUND).await?;
            let department: Uuid = sqlx::query_scalar("INSERT INTO departments(organization_id,name,id) VALUES($1,'excluded department',$2) RETURNING id")
                .bind(excluded).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
            call(&app, &super_token, Method::PUT, &format!("/api/departments/{department}"), Some(json!({"name":"forbidden"})), StatusCode::NOT_FOUND).await?;
            call(&app, &super_token, Method::DELETE, &format!("/api/departments/{department}"), None, StatusCode::NOT_FOUND).await?;
        }
        let allowed_department = call(&app, &super_token, Method::POST, "/api/departments", Some(json!({"organizationId":leaf,"name":"leaf department"})), StatusCode::OK).await?;
        let department = allowed_department["id"].as_str().ok_or_else(||anyhow!("department ID missing"))?;
        get(&app, &super_token, &format!("/api/departments/tree?organizationId={leaf}"), StatusCode::OK).await?;
        call(&app, &super_token, Method::PUT, &format!("/api/departments/{department}"), Some(json!({"name":"updated leaf department"})), StatusCode::OK).await?;
        call(&app, &super_token, Method::DELETE, &format!("/api/departments/{department}"), None, StatusCode::OK).await?;
        call(&app, &super_token, Method::PUT, &format!("/api/organizations/{leaf}"), Some(json!({"description":"in-scope leaf"})), StatusCode::OK).await?;
        get(&app, &super_token, &format!("/api/organizations/tree?tenantId={other_tenant}"), StatusCode::NOT_FOUND).await?;
        sqlx::query("UPDATE tenants SET is_platform=true WHERE id=$1")
            .bind(tenant).execute(pool).await?;
        ensure!(!state.is_platform_context(&current_user).await?, "platform child inherited global resource scope");
        let child_profile = get(&app, &super_token, "/api/auth/profile", StatusCode::OK).await?;
        ensure!(child_profile["tenant"]["isPlatform"]==true && child_profile["platformContext"]==false,
            "platform child profile advertised global management context");
        for excluded in [root,sibling,foreign] {
            ensure!(state.ensure_org_scope(&current_user, excluded, "组织").await.is_err(), "platform child helper allowed {excluded}");
            get(&app, &super_token, &format!("/api/departments/tree?organizationId={excluded}"), StatusCode::NOT_FOUND).await?;
        }
        sqlx::query("INSERT INTO memberships(user_id,organization_id,id) VALUES($1,$2,$3)")
            .bind(super_admin).bind(root).bind(crate::util::uuid7::new_uuid()).execute(pool).await?;
        sqlx::query("INSERT INTO organization_applications(organization_id,application_id) VALUES($1,$2) ON CONFLICT DO NOTHING")
            .bind(root).bind(app_id).execute(pool).await?;
        for granted in [menu,org_menu] {
            sqlx::query("INSERT INTO organization_menus(organization_id,menu_id) VALUES($1,$2) ON CONFLICT DO NOTHING")
                .bind(root).bind(granted).execute(pool).await?;
        }
        let root_role: Uuid = sqlx::query_scalar("INSERT INTO roles(tenant_id,organization_id,name,id) VALUES($1,$2,'平台组织管理员',$3) RETURNING id")
            .bind(tenant).bind(root).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        for granted in [menu,org_menu] {
            sqlx::query("INSERT INTO role_menus(role_id,menu_id) VALUES($1,$2)")
                .bind(root_role).bind(granted).execute(pool).await?;
        }
        sqlx::query("INSERT INTO membership_roles(id,membership_id,organization_id,tenant_id,role_id,valid_from) SELECT $1,id,organization_id,$2,$3,now()-interval '1 minute' FROM memberships WHERE user_id=$4 AND organization_id=$5 AND member_type='EMPLOYEE'")
            .bind(crate::util::uuid7::new_uuid()).bind(tenant).bind(root_role).bind(super_admin).bind(root).execute(pool).await?;
        let root_token = session(pool, super_admin, tenant, root).await?;
        // Scope helpers now revalidate the concrete session. A root context
        // needs a newly issued root-bound session, not the child's session ID.
        let root_user = crate::extractors::CurrentUser {
            org_id: root, session_id: signed_session_id(&root_token)?, ..current_user.clone()
        };
        ensure!(state.is_platform_context(&root_user).await? && state.scoped_org_ids(&root_user).await?.is_none(), "actual platform root lost global management scope");
        state.ensure_org_scope(&root_user, foreign, "组织").await?;
        let root_profile = get(&app, &root_token, "/api/auth/profile", StatusCode::OK).await?;
        ensure!(root_profile["tenant"]["isPlatform"]==true && root_profile["platformContext"]==true,
            "platform root profile omitted global management context");
        get(&app, &root_token, &format!("/api/organizations/tree?tenantId={other_tenant}"), StatusCode::OK).await?;
        get(&app, &root_token, &format!("/api/departments/tree?organizationId={foreign}"), StatusCode::OK).await?;
        let platform_choices = get(&app, &manager_token, "/api/departments/organizations", StatusCode::OK).await?;
        ensure!(platform_choices == choices, "platform context expanded the selector scope");
        sqlx::query("INSERT INTO membership_roles(id,membership_id,organization_id,tenant_id,role_id,valid_from) SELECT $1,id,organization_id,$2,$3,now()-interval '1 minute' FROM memberships WHERE user_id=$4 AND organization_id=$5 AND member_type='EMPLOYEE'")
            .bind(crate::util::uuid7::new_uuid()).bind(tenant).bind(role).bind(manager).bind(leaf).execute(pool).await?;
        let leaf_token = session(pool, manager, tenant, leaf).await?;
        let leaf_choices = get(&app, &leaf_token, "/api/departments/organizations", StatusCode::OK).await?;
        ensure!(leaf_choices.as_array().is_some_and(|nodes| nodes.len() == 1)
            && leaf_choices[0]["id"] == json!(leaf)
            && leaf_choices[0]["parentId"].is_null()
            && leaf_choices[0]["children"] == json!([]), "leaf context did not return its own selectable root");
        sqlx::query("DELETE FROM role_menus WHERE role_id=$1")
            .bind(role).execute(pool).await?;
        get(&app, &manager_token, "/api/departments/organizations", StatusCode::FORBIDDEN).await?;
        // The employee projection is exercised with newly selected canonical
        // sources; the retired bearer context-switch route stays closed. BFF
        // tests own the Cookie-bound selection/consume transaction contract.
        let selected_child = session(pool, super_admin, tenant, current).await?;
        call(&app, &selected_child, Method::POST, "/api/auth/context", Some(json!({"organizationId":root})), StatusCode::NOT_FOUND).await?;
        let selected_root = session(pool, super_admin, tenant, root).await?;
        let root_view = get(&app, &selected_root, "/api/auth/profile", StatusCode::OK).await?;
        ensure!(root_view["platformContext"]==true && root_view["tenant"]["isPlatform"]==true,
            "newly selected platform root omitted its management context");
        let selected_child = session(pool, super_admin, tenant, current).await?;
        let child_view = get(&app, &selected_child, "/api/auth/profile", StatusCode::OK).await?;
        ensure!(child_view["platformContext"]==false && child_view["tenant"]["isPlatform"]==true,
            "newly selected platform child retained root management context");
        Ok(())
    }.await;
    database.finish(result).await
}

#[tokio::test]
#[ignore = "creates and drops an isolated PostgreSQL database using TEST_DATABASE_URL"]
async fn department_member_assignment_directory_is_scoped_and_read_only() -> Result<()> {
    let database = Database::create().await?;
    let result = async {
        let pool = &database.pool;
        let tenant: Uuid = sqlx::query_scalar("INSERT INTO tenants(name,code,status,id) VALUES('员工部门选择','member-department','DISABLED',$1) RETURNING id")
            .bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        let foreign_tenant: Uuid = sqlx::query_scalar("INSERT INTO tenants(name,code,status,id) VALUES('外部租户','foreign-member-department','DISABLED',$1) RETURNING id")
            .bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        let root = organization(pool, tenant, None, "root").await?;
        sqlx::query("UPDATE tenants SET status='ENABLED' WHERE id=$1").bind(tenant).execute(pool).await?;
        let current = organization(pool, tenant, Some(root), "current").await?;
        let child = organization(pool, tenant, Some(current), "child").await?;
        let sibling = organization(pool, tenant, Some(root), "sibling").await?;
        let foreign = organization(pool, foreign_tenant, None, "foreign").await?;
        sqlx::query("UPDATE tenants SET status='ENABLED' WHERE id=$1").bind(foreign_tenant).execute(pool).await?;
        let manager = user(pool, "member-maintainer", current, false).await?;
        let denied = user(pool, "member-no-permission", current, false).await?;
        let app_id: Uuid = sqlx::query_scalar("INSERT INTO applications(name,code,id) VALUES('系统管理','system',$1) RETURNING id")
            .bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        let menu: Uuid = sqlx::query_scalar("INSERT INTO menus(application_id,title,permission,type,id) VALUES($1,'维护员工','system:user:write','BUTTON',$2) RETURNING id")
            .bind(app_id).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        sqlx::query("INSERT INTO tenant_applications(tenant_id,application_id) VALUES($1,$2)")
            .bind(tenant).bind(app_id).execute(pool).await?;
        sqlx::query("INSERT INTO tenant_menus(tenant_id,menu_id) VALUES($1,$2)")
            .bind(tenant).bind(menu).execute(pool).await?;
        for org in [root, current, child] {
            sqlx::query("INSERT INTO organization_applications(organization_id,application_id) VALUES($1,$2)")
                .bind(org).bind(app_id).execute(pool).await?;
            sqlx::query("INSERT INTO organization_menus(organization_id,menu_id) VALUES($1,$2)")
                .bind(org).bind(menu).execute(pool).await?;
        }
        let role: Uuid = sqlx::query_scalar("INSERT INTO roles(tenant_id,organization_id,name,id) VALUES($1,$2,'员工维护者',$3) RETURNING id")
            .bind(tenant).bind(current).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        sqlx::query("INSERT INTO role_menus(role_id,menu_id) VALUES($1,$2)")
            .bind(role).bind(menu).execute(pool).await?;
        sqlx::query("INSERT INTO membership_roles(id,membership_id,organization_id,tenant_id,role_id,valid_from) SELECT $1,id,organization_id,$2,$3,now()-interval '1 minute' FROM memberships WHERE user_id=$4 AND organization_id=$5 AND member_type='EMPLOYEE'")
            .bind(crate::util::uuid7::new_uuid()).bind(tenant).bind(role).bind(manager).bind(current).execute(pool).await?;
        let department: Uuid = sqlx::query_scalar("INSERT INTO departments(organization_id,name,code,description,id) VALUES($1,'可分配部门','assignable','仅管理者可见说明',$2) RETURNING id")
            .bind(child).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        let nested: Uuid = sqlx::query_scalar("INSERT INTO departments(organization_id,parent_id,name,id) VALUES($1,$2,'下级部门',$3) RETURNING id")
            .bind(child).bind(department).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        let mut permissions = pool.begin().await?;
        crate::database::permissions::initialize_in_tx(&mut permissions).await?;
        permissions.commit().await?;
        let config = Config::from_values(&HashMap::from([
            ("APPLICATION_ENVIRONMENT".into(), "development".into()),
            ("DATABASE_URL".into(), "postgres://unused/member-department-test".into()),
            ("JWT_SECRET".into(), SECRET.into()),
        ]))?;
        let app = routes::api_router().with_state(crate::sso_test_fixture::state(pool.clone(), Arc::new(config)));
        let token = session(pool, manager, tenant, current).await?;
        let denied_token = session(pool, denied, tenant, current).await?;
        let directory_path = format!("/api/departments/tree?organizationId={child}&purpose=member-assignment");
        get(&app, &denied_token, &directory_path, StatusCode::FORBIDDEN).await?;
        get(&app, &token, &format!("/api/departments/tree?organizationId={child}"), StatusCode::FORBIDDEN).await?;
        get(&app, &token, "/api/departments/organizations", StatusCode::FORBIDDEN).await?;
        let directory = get(&app, &token, &directory_path, StatusCode::OK).await?;
        ensure!(directory.as_array().is_some_and(|nodes| nodes.len()==1)
            && directory[0]["id"] == json!(department) && directory[0]["organizationId"] == json!(child)
            && directory[0]["children"][0]["id"] == json!(nested), "member assignment tree shape or scope differs");
        ensure!(directory[0].get("description").is_none() && directory[0].get("sortOrder").is_none(),
            "assignment directory exposed department management fields");
        for excluded in [root, sibling, foreign, crate::util::uuid7::new_uuid()] {
            get(&app, &token, &format!("/api/departments/tree?organizationId={excluded}&purpose=member-assignment"), StatusCode::NOT_FOUND).await?;
        }
        call(&app, &token, Method::POST, "/api/departments?purpose=member-assignment",
            Some(json!({"organizationId":child,"name":"无权创建"})), StatusCode::FORBIDDEN).await?;
        call(&app, &token, Method::PUT, &format!("/api/departments/{department}?purpose=member-assignment"),
            Some(json!({"name":"无权更新"})), StatusCode::FORBIDDEN).await?;
        call(&app, &token, Method::DELETE, &format!("/api/departments/{department}?purpose=member-assignment"), None, StatusCode::FORBIDDEN).await?;
        let unchanged: (i64, String) = sqlx::query_as("SELECT (SELECT count(*) FROM departments WHERE organization_id=$1),name FROM departments WHERE id=$2")
            .bind(child).bind(department).fetch_one(pool).await?;
        ensure!(unchanged == (2, "可分配部门".into()), "assignment directory permission permitted department mutations");
        Ok(())
    }.await;
    database.finish(result).await
}
