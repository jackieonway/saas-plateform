//! Selected tenant/organization authorization isolation on an owned, migrated database.
//! Run with `cargo test authorization_isolation -- --ignored --nocapture`.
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

const SECRET: &str = "authorization-isolation-tests-only";

#[tokio::test]
#[ignore = "creates and drops an isolated PostgreSQL database using TEST_DATABASE_URL"]
async fn authorization_delegation_boundaries_and_descendant_revocation() -> Result<()> {
    let database = Database::create().await?;
    let pool = &database.pool;
    let result = async {
        let tenant: Uuid = sqlx::query_scalar("INSERT INTO tenants(name,code,is_platform,id) VALUES('Delegation platform','admin-tenant',true,$1) RETURNING id")
            .bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        let root = organization(pool, tenant, None, "Delegation root").await?;
        let branch = organization(pool, tenant, Some(root), "Delegation branch").await?;
        let store = organization(pool, tenant, Some(branch), "Delegation store").await?;
        sqlx::query("UPDATE organizations SET organization_type='STORE' WHERE id=$1").bind(store).execute(pool).await?;
        let application: Uuid = sqlx::query_scalar("INSERT INTO applications(name,code,id) VALUES('Delegation system','system',$1) RETURNING id")
            .bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        sqlx::query("INSERT INTO tenant_applications(tenant_id,application_id) VALUES($1,$2)").bind(tenant).bind(application).execute(pool).await?;
        for org in [root, branch, store] {
            sqlx::query("INSERT INTO organization_applications(organization_id,application_id) VALUES($1,$2)").bind(org).bind(application).execute(pool).await?;
        }
        let mut menus = HashMap::new();
        for code in ["system:organization", "system:user:write", "system:role:assign", "system:authorization", "system:role", "system:tenant", "system:oauth", "system:oauth:view", "business:read", "business:write"] {
            let menu: Uuid = sqlx::query_scalar("INSERT INTO menus(application_id,title,permission,type,id) VALUES($1,$2,$2,'MENU',$3) RETURNING id")
                .bind(application).bind(code).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
            menus.insert(code, menu);
            grant_menu(pool, tenant, root, menu).await?;
        }
        for code in ["system:organization", "system:user:write", "system:role:assign", "system:authorization", "system:role", "business:read"] { grant_menu(pool, tenant, branch, menus[code]).await?; }
        grant_menu(pool, tenant, store, menus["business:read"]).await?;
        let admin = user(pool, "delegation-platform", root, true).await?;
        let branch_admin = user(pool, "delegation-branch", branch, false).await?;
        let role_editor = user(pool, "delegation-role-editor", branch, false).await?;
        let store_user = user(pool, "delegation-store", store, false).await?;
        let ordinary_platform = user(pool, "delegation-ordinary-platform", root, false).await?;
        let creator = user(pool, "delegation-org-creator", branch, false).await?;
        let mut editor_role = Uuid::nil();
        for (subject, org, code, permissions) in [
            (branch_admin, branch, "branch_admin", vec!["system:organization", "system:user:write", "system:role:assign", "system:authorization", "system:role", "business:read"]),
            (role_editor, branch, "role_editor", vec!["system:role"]),
            (store_user, store, "store_user", vec!["business:read"]),
            (ordinary_platform, root, "ordinary_platform", vec!["system:tenant", "system:authorization"]),
            (creator, branch, "creator", vec!["system:organization"]),
        ] {
            let role: Uuid = sqlx::query_scalar("INSERT INTO roles(tenant_id,organization_id,name,code,id) VALUES($1,$2,$3,$3,$4) RETURNING id")
                .bind(tenant).bind(org).bind(code).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
            sqlx::query("INSERT INTO user_roles(user_id,role_id,organization_id) VALUES($1,$2,$3)").bind(subject).bind(role).bind(org).execute(pool).await?;
            for permission in permissions { sqlx::query("INSERT INTO role_menus(role_id,menu_id) VALUES($1,$2)").bind(role).bind(menus[permission]).execute(pool).await?; }
            if subject == role_editor { editor_role = role; }
        }
        let config = Config::from_values(&HashMap::from([
            ("APPLICATION_ENVIRONMENT".into(), "development".into()),
            ("DATABASE_URL".into(), "postgres://unused/delegation-test".into()),
            ("JWT_SECRET".into(), SECRET.into()),
        ]))?;
        let app = routes::api_router().with_state(crate::sso_test_fixture::state(pool.clone(), Arc::new(config)));
        let admin_token = session(pool, admin, tenant, root).await?;
        let branch_token = session(pool, branch_admin, tenant, branch).await?;
        let editor_token = session(pool, role_editor, tenant, branch).await?;
        let store_token = session(pool, store_user, tenant, store).await?;
        let ordinary_token = session(pool, ordinary_platform, tenant, root).await?;
        let creator_token = session(pool, creator, tenant, branch).await?;
        let created = call(&app, &creator_token, Method::POST, "/api/organizations", Some(json!({
            "tenantId":tenant,"parentId":branch,"name":"Delegation limited child","code":"limited-child","organizationType":"BRANCH"
        })), StatusCode::OK).await?;
        let created_id: Uuid = created["id"].as_str().ok_or_else(|| anyhow!("missing created organization"))?.parse()?;
        let inherited: Vec<String> = sqlx::query_scalar("SELECT m.permission FROM organization_menus om JOIN menus m ON m.id=om.menu_id WHERE om.organization_id=$1 ORDER BY m.permission")
            .bind(created_id).fetch_all(pool).await?;
        ensure!(inherited == vec!["system:organization"], "organization initialization expanded creator delegation: {inherited:?}");
        call(&app, &branch_token, Method::POST, "/api/organizations", Some(json!({
            "tenantId":tenant,"parentId":branch,"name":"Forbidden contact child","code":"forbidden-contact-child","organizationType":"BRANCH",
            "contactName":"Forbidden Contact","contactPhone":"13800001111"
        })), StatusCode::FORBIDDEN).await?;
        call(&app, &branch_token, Method::POST, &format!("/api/organizations/{branch}/initialize-administrator"), None, StatusCode::FORBIDDEN).await?;
        let self_options = call(&app, &branch_token, Method::GET, &format!("/api/organizations/{branch}/authorizations"), None, StatusCode::OK).await?;
        ensure!(self_options["canManage"] == false, "self ceiling editor remained writable");
        call(&app, &branch_token, Method::PUT, &format!("/api/organizations/{branch}/authorizations"), Some(json!({"menus":[{"menuId":menus["business:write"],"authorized":true}]})), StatusCode::FORBIDDEN).await?;
        let store_options = call(&app, &admin_token, Method::GET, &format!("/api/organizations/{store}/authorizations"), None, StatusCode::OK).await?;
        let catalog = store_options.to_string();
        for excluded in ["system:tenant", "system:oauth", "system:authorization", "system:organization"] { ensure!(!catalog.contains(excluded), "store candidate exposed {excluded}"); }
        ensure!(catalog.contains("business:read"), "valid store permission disappeared");
        let role_options = call(&app, &editor_token, Method::GET, &format!("/api/roles/{editor_role}/menu-options"), None, StatusCode::OK).await?;
        ensure!(role_options.to_string().contains("system:role") && !role_options.to_string().contains("business:write"), "role-only picker did not respect delegation");
        call(&app, &editor_token, Method::GET, &format!("/api/organizations/{branch}/authorizations"), None, StatusCode::FORBIDDEN).await?;
        call(&app, &editor_token, Method::PUT, &format!("/api/roles/{editor_role}/menus"), Some(json!({"menuIds":[menus["system:role"],menus["business:read"]]})), StatusCode::FORBIDDEN).await?;
        let initial = call(&app, &store_token, Method::GET, "/api/auth/permissions", None, StatusCode::OK).await?;
        ensure!(initial["permissions"] == json!(["business:read"]), "initial descendant permission missing");
        call(&app, &admin_token, Method::PUT, &format!("/api/organizations/{branch}/authorizations"), Some(json!({"menus":[{"menuId":menus["business:read"],"authorized":false}]})), StatusCode::OK).await?;
        let revoked = call(&app, &store_token, Method::GET, "/api/auth/permissions", None, StatusCode::OK).await?;
        ensure!(revoked["permissions"] == json!([]), "parent withdrawal did not revoke descendant runtime grant");
        call(&app, &admin_token, Method::PUT, &format!("/api/organizations/{branch}/authorizations"), Some(json!({"menus":[{"menuId":menus["business:read"],"authorized":true}]})), StatusCode::OK).await?;
        let restored = call(&app, &store_token, Method::GET, "/api/auth/permissions", None, StatusCode::OK).await?;
        ensure!(restored["permissions"] == json!([]), "restoring parent resurrected withdrawn child grants");
        let application_new: Uuid = sqlx::query_scalar("INSERT INTO applications(name,code,id) VALUES('New catalog app','delegation-new',$1) RETURNING id")
            .bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        let menu_new: Uuid = sqlx::query_scalar("INSERT INTO menus(application_id,title,permission,type,id) VALUES($1,'New catalog capability','new:read','MENU',$2) RETURNING id")
            .bind(application_new).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        let new_grant = json!({"applications":[{"applicationId":application_new,"authorized":true}],"menus":[{"menuId":menu_new,"authorized":true}]});
        let ordinary_options = call(&app, &ordinary_token, Method::GET, &format!("/api/tenants/{tenant}/authorizations"), None, StatusCode::OK).await?;
        ensure!(!ordinary_options.to_string().contains(&application_new.to_string()), "application outside delegation appeared in tenant candidates");
        let root_options = call(&app, &admin_token, Method::GET, &format!("/api/tenants/{tenant}/authorizations"), None, StatusCode::OK).await?;
        ensure!(root_options.to_string().contains(&application_new.to_string()), "root catalog delegation could not discover a new application");
        call(&app, &ordinary_token, Method::PUT, &format!("/api/tenants/{tenant}/authorizations"), Some(json!({"applications":[{"applicationId":application_new,"authorized":true}]})), StatusCode::FORBIDDEN).await?;
        call(&app, &ordinary_token, Method::PUT, &format!("/api/tenants/{tenant}/authorizations"), Some(new_grant.clone()), StatusCode::FORBIDDEN).await?;
        call(&app, &admin_token, Method::PUT, &format!("/api/tenants/{tenant}/authorizations"), Some(new_grant), StatusCode::OK).await?;
        let root_runtime = call(&app, &admin_token, Method::GET, "/api/auth/permissions", None, StatusCode::OK).await?;
        ensure!(!root_runtime.to_string().contains("new:read"), "catalog delegation bypassed actual organization runtime grants");
        let disabled_app: Uuid = sqlx::query_scalar("INSERT INTO applications(name,code,status,id) VALUES('Disabled app','delegation-disabled','DISABLED',$1) RETURNING id")
            .bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        let disabled_options = call(&app, &admin_token, Method::GET, &format!("/api/tenants/{tenant}/authorizations"), None, StatusCode::OK).await?;
        ensure!(!disabled_options.to_string().contains(&disabled_app.to_string()), "disabled app appeared in tenant candidates");
        call(&app, &admin_token, Method::PUT, &format!("/api/tenants/{tenant}/authorizations"), Some(json!({"applications":[{"applicationId":disabled_app,"authorized":true}]})), StatusCode::FORBIDDEN).await?;
        sqlx::query("INSERT INTO tenant_applications(tenant_id,application_id) VALUES($1,$2)").bind(tenant).bind(disabled_app).execute(pool).await?;
        call(&app, &ordinary_token, Method::PUT, &format!("/api/tenants/{tenant}/authorizations"), Some(json!({"applications":[{"applicationId":disabled_app,"authorized":false},{"applicationId":application_new,"authorized":false}]})), StatusCode::OK).await?;
        let retained: i64 = sqlx::query_scalar("SELECT count(*) FROM tenant_applications WHERE tenant_id=$1 AND application_id=ANY($2)")
            .bind(tenant).bind(vec![disabled_app,application_new]).fetch_one(pool).await?;
        ensure!(retained == 0, "revoking an old disabled or nondelegable app was rejected");
        let empty_app: Uuid = sqlx::query_scalar("INSERT INTO applications(name,code,id) VALUES('Empty app','delegation-empty',$1) RETURNING id")
            .bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        let empty_options = call(&app, &admin_token, Method::GET, &format!("/api/tenants/{tenant}/authorizations"), None, StatusCode::OK).await?;
        ensure!(empty_options.to_string().contains(&empty_app.to_string()), "catalog administrator lost an enabled app without menus");
        call(&app, &admin_token, Method::PUT, &format!("/api/tenants/{tenant}/authorizations"), Some(json!({"applications":[{"applicationId":empty_app,"authorized":true}]})), StatusCode::OK).await?;
        let created_tenant = call(&app, &ordinary_token, Method::POST, "/api/tenants", Some(json!({"name":"Limited tenant","code":"delegation-limited-tenant","tenantType":"COMPANY"})), StatusCode::OK).await?;
        let limited_tenant: Uuid = created_tenant["id"].as_str().ok_or_else(|| anyhow!("missing created tenant"))?.parse()?;
        let extra: Vec<String> = sqlx::query_scalar("SELECT m.permission FROM tenant_menus tm JOIN menus m ON m.id=tm.menu_id WHERE tm.tenant_id=$1 ORDER BY m.permission")
            .bind(limited_tenant).fetch_all(pool).await?;
        ensure!(extra == vec!["system:authorization"], "tenant initialization exceeded creator delegation: {extra:?}");
        call(&app, &ordinary_token, Method::POST, "/api/tenants", Some(json!({
            "name":"Forbidden contact tenant","code":"delegation-contact-tenant","tenantType":"COMPANY",
            "contactName":"Forbidden Tenant Contact","contactPhone":"13800002222"
        })), StatusCode::FORBIDDEN).await?;
        Ok(())
    }.await;
    database.finish(result).await
}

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

struct Database {
    pool: PgPool,
    admin: PgPool,
    name: String,
}

impl Database {
    async fn create() -> Result<Self> {
        let options = database_options()?;
        let admin = PgPoolOptions::new()
            .max_connections(1)
            .acquire_timeout(Duration::from_secs(10))
            .connect_with(options.clone())
            .await
            .map_err(|_| anyhow!("test database administration connection failed"))?;
        let name = format!(
            "authorization_isolation_test_{}",
            crate::util::uuid7::new_uuid().simple()
        );
        sqlx::query(&format!("CREATE DATABASE \"{name}\""))
            .execute(&admin)
            .await
            .map_err(|_| {
                anyhow!("creating isolated authorization isolation test database failed")
            })?;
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
                    "isolated authorization isolation test database connection failed"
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
                .finish(Err(anyhow!(
                    "isolated authorization isolation test migrations failed"
                )))
                .await?;
            return Err(anyhow!(
                "isolated authorization isolation test migrations failed"
            ));
        }
        Ok(database)
    }

    async fn finish(self, result: Result<()>) -> Result<()> {
        ensure!(
            self.name.starts_with("authorization_isolation_test_")
                && self
                    .name
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '_'),
            "refusing cleanup outside the owned authorization isolation test database"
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
            "authorization isolations cleanup assertions_ok={} database_removed={} pool_closed={}",
            result.is_ok(),
            removed,
            finally_closed
        );
        result?;
        ensure!(
            removed && finally_closed,
            "isolated authorization isolation test cleanup failed"
        );
        Ok(())
    }
}

async fn organization(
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

async fn user(pool: &PgPool, name: &str, org: Uuid, super_admin: bool) -> Result<Uuid> {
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

async fn session(pool: &PgPool, user: Uuid, tenant: Uuid, org: Uuid) -> Result<String> {
    crate::sso_test_fixture::token(pool, user, tenant, org, SECRET).await
}

async fn call(
    app: &Router,
    token: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
    expected: StatusCode,
) -> Result<Value> {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Body::from(
            body.map(|body| body.to_string()).unwrap_or_default(),
        ))?;
    let response = tokio::time::timeout(Duration::from_secs(30), app.clone().oneshot(request))
        .await
        .map_err(|_| anyhow!("authorization isolation request timed out"))??;
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await?;
    let body: Value = if bytes.is_empty() {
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

async fn grant_menu(pool: &PgPool, tenant: Uuid, org: Uuid, menu: Uuid) -> Result<()> {
    sqlx::query("INSERT INTO tenant_menus(tenant_id,menu_id) VALUES($1,$2) ON CONFLICT DO NOTHING")
        .bind(tenant)
        .bind(menu)
        .execute(pool)
        .await?;
    sqlx::query("INSERT INTO organization_menus(organization_id,menu_id) VALUES($1,$2) ON CONFLICT DO NOTHING")
        .bind(org).bind(menu).execute(pool).await?;
    Ok(())
}

#[tokio::test]
#[ignore = "creates and drops an isolated PostgreSQL database using TEST_DATABASE_URL"]
async fn authorization_isolation_respects_selected_tenant_and_revocation() -> Result<()> {
    let database = Database::create().await?;
    let pool = &database.pool;
    let result = async {
        let platform: Uuid = sqlx::query_scalar(
            "INSERT INTO tenants(name,code,is_platform,id) VALUES('Isolation platform','admin-tenant',true,$1) RETURNING id",
        ).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        let tenant: Uuid = sqlx::query_scalar(
            "INSERT INTO tenants(name,code,id) VALUES('Isolation tenant','isolation-a',$1) RETURNING id",
        ).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        let foreign_tenant: Uuid = sqlx::query_scalar(
            "INSERT INTO tenants(name,code,id) VALUES('Isolation foreign','isolation-b',$1) RETURNING id",
        ).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        let platform_org = organization(pool, platform, None, "Isolation platform org").await?;
        let org = organization(pool, tenant, None, "Isolation org").await?;
        let foreign_org = organization(pool, foreign_tenant, None, "Isolation foreign org").await?;
        let admin = user(pool, "isolation-global-admin", platform_org, true).await?;
        sqlx::query("INSERT INTO memberships(user_id,organization_id,id) VALUES($1,$2,$3)")
            .bind(admin).bind(org).bind(crate::util::uuid7::new_uuid()).execute(pool).await?;
        let scoped = user(pool, "isolation-scoped-admin", org, false).await?;
        let foreign_user = user(pool, "isolation-foreign-user", foreign_org, false).await?;
        let app_id: Uuid = sqlx::query_scalar(
            "INSERT INTO applications(name,code,id) VALUES('Isolation system','system',$1) RETURNING id",
        ).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        let denied_app: Uuid = sqlx::query_scalar(
            "INSERT INTO applications(name,code,id) VALUES('Isolation denied app','isolation-denied',$1) RETURNING id",
        ).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        let mut menus = HashMap::new();
        for permission in ["system:tenant", "system:organization", "system:user", "system:role", "system:application", "system:menu", "notification:publish"] {
            let menu: Uuid = sqlx::query_scalar(
                "INSERT INTO menus(application_id,title,permission,type,id) VALUES($1,$2,$2,'MENU',$3) RETURNING id",
            ).bind(app_id).bind(permission).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
            menus.insert(permission, menu);
        }
        let denied_menu: Uuid = sqlx::query_scalar(
            "INSERT INTO menus(application_id,title,permission,type,id) VALUES($1,'Denied data','denied:data','MENU',$2) RETURNING id",
        ).bind(denied_app).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        sqlx::query("INSERT INTO tenant_applications(tenant_id,application_id) VALUES($1,$2)")
            .bind(tenant).bind(app_id).execute(pool).await?;
        sqlx::query("INSERT INTO organization_applications(organization_id,application_id) VALUES($1,$2)")
            .bind(org).bind(app_id).execute(pool).await?;
        sqlx::query("INSERT INTO tenant_applications(tenant_id,application_id) VALUES($1,$2)")
            .bind(platform).bind(app_id).execute(pool).await?;
        sqlx::query("INSERT INTO organization_applications(organization_id,application_id) VALUES($1,$2)")
            .bind(platform_org).bind(app_id).execute(pool).await?;
        for menu in menus.values() {
            grant_menu(pool, platform, platform_org, *menu).await?;
        }
        for permission in ["system:organization", "system:user", "system:role"] {
            grant_menu(pool, tenant, org, menus[permission]).await?;
        }
        // Menu grants alone cannot bypass an absent application grant.
        grant_menu(pool, tenant, org, denied_menu).await?;
        let role: Uuid = sqlx::query_scalar(
            "INSERT INTO roles(tenant_id,organization_id,name,code,id) VALUES($1,$2,'超级管理员','tenant_admin',$3) RETURNING id",
        ).bind(tenant).bind(org).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        sqlx::query("INSERT INTO user_roles(user_id,role_id,organization_id) VALUES($1,$2,$3)")
            .bind(scoped).bind(role).bind(org).execute(pool).await?;
        sqlx::query("INSERT INTO role_menus(role_id,menu_id) VALUES($1,$2),($1,$3)")
            .bind(role).bind(menus["system:user"]).bind(menus["system:tenant"]).execute(pool).await?;
        let config = Config::from_values(&HashMap::from([
            ("APPLICATION_ENVIRONMENT".into(), "development".into()),
            ("DATABASE_URL".into(), "postgres://unused/authorization-isolation-test".into()),
            ("JWT_SECRET".into(), SECRET.into()),
        ]))?;
        let app = routes::api_router().with_state(crate::sso_test_fixture::state(pool.clone(), Arc::new(config)));
        let selected = session(pool, admin, tenant, org).await?;
        let platform_session = session(pool, admin, platform, platform_org).await?;
        let scoped_session = session(pool, scoped, tenant, org).await?;
        let menu_path = format!("/api/auth/menus?applicationId={app_id}");
        let permissions = call(&app, &selected, Method::GET, "/api/auth/permissions", None, StatusCode::OK).await?;
        ensure!(permissions["permissions"] == json!(["system:organization", "system:role", "system:user"]),
            "ordinary tenant global administrator exceeded current application/menu grants: {permissions}");
        let menu_result = call(&app, &selected, Method::GET, &menu_path, None, StatusCode::OK).await?;
        ensure!(menu_result["menus"].as_array().is_some_and(|items| items.len() == 3),
            "ordinary tenant menu tree was not bounded");
        let denied_menus = call(&app, &selected, Method::GET,
            &format!("/api/auth/menus?applicationId={denied_app}"), None, StatusCode::OK).await?;
        ensure!(denied_menus["menus"] == json!([]), "unauthorized app exposed menu data");
        let profile = call(&app, &selected, Method::GET, "/api/auth/profile", None, StatusCode::OK).await?;
        ensure!(profile["applications"].as_array().is_some_and(|apps| apps.len() == 1)
            && profile["applications"][0]["id"] == json!(app_id), "unauthorized app entered usable profile apps");
        for path in ["/api/tenants", "/api/applications", "/api/monitor/overview"] {
            call(&app, &selected, Method::GET, path, None, StatusCode::FORBIDDEN).await?;
        }
        let choices = call(&app, &selected, Method::GET, "/api/tenants/options", None, StatusCode::OK).await?;
        ensure!(choices == json!([{"id":tenant,"name":"Isolation tenant","code":"isolation-a","isPlatform":false,"status":"ENABLED","expiresAt":null}]),
            "tenant choices leaked another tenant or detailed management data");
        call(&app, &selected, Method::GET, &format!("/api/menus/tree?applicationId={app_id}"), None, StatusCode::FORBIDDEN).await?;
        call(&app, &selected, Method::POST, "/api/apps/session-token", Some(json!({"appCode":"isolation-denied"})), StatusCode::FORBIDDEN).await?;
        let users = call(&app, &selected, Method::GET, &format!("/api/users?tenantId={foreign_tenant}&size=100"), None, StatusCode::OK).await?;
        ensure!(!users.to_string().contains(&foreign_user.to_string())
            && !users.to_string().contains(&foreign_org.to_string()), "ordinary context leaked foreign user or memberships");
        call(&app, &selected, Method::GET, &format!("/api/users/{foreign_user}/memberships"), None, StatusCode::NOT_FOUND).await?;
        call(&app, &selected, Method::GET, &format!("/api/organizations/tree?tenantId={foreign_tenant}"), None, StatusCode::NOT_FOUND).await?;
        let search = call(&app, &selected, Method::GET, "/api/search?q=Isolation", None, StatusCode::OK).await?;
        ensure!(search["tenants"] == json!([]) && !search.to_string().contains(&foreign_tenant.to_string())
            && !search.to_string().contains(&foreign_org.to_string()), "search bypassed grants or current tenant scope");
        let scoped_perms = call(&app, &scoped_session, Method::GET, "/api/auth/permissions", None, StatusCode::OK).await?;
        ensure!(scoped_perms["permissions"] == json!(["system:user"]), "scoped administrator role bypassed tenant grant ceiling");
        call(&app, &scoped_session, Method::GET, "/api/tenants", None, StatusCode::FORBIDDEN).await?;
        let platform_tenants = call(&app, &platform_session, Method::GET, "/api/tenants", None, StatusCode::OK).await?;
        ensure!(platform_tenants["total"] == 3, "platform context lost legitimate cross-tenant visibility");
        let platform_choices = call(&app, &platform_session, Method::GET, "/api/tenants/options", None, StatusCode::OK).await?;
        ensure!(platform_choices.as_array().is_some_and(|choices| choices.len() == 3),
            "platform context lost legitimate tenant choices");
        call(&app, &platform_session, Method::GET, "/api/applications", None, StatusCode::OK).await?;
        let platform_perms = call(&app, &platform_session, Method::GET, "/api/auth/permissions", None, StatusCode::OK).await?;
        ensure!(platform_perms["permissions"].as_array().is_some_and(|perms| perms.len() == menus.len()
            && perms.contains(&json!("system:tenant")) && !perms.contains(&json!("denied:data"))),
            "platform super administrator did not respect its current organization grants");
        grant_menu(pool, tenant, org, menus["system:tenant"]).await?;
        call(&app, &selected, Method::GET, "/api/tenants", None, StatusCode::FORBIDDEN).await?;
        call(&app, &selected, Method::GET, &format!("/api/tenants/{foreign_tenant}/authorizations"), None, StatusCode::FORBIDDEN).await?;
        sqlx::query("DELETE FROM organization_menus WHERE organization_id=$1 AND menu_id=$2")
            .bind(org).bind(menus["system:tenant"]).execute(pool).await?;
        call(&app, &selected, Method::GET, "/api/tenants", None, StatusCode::FORBIDDEN).await?;
        sqlx::query("DELETE FROM tenant_menus WHERE tenant_id=$1 AND menu_id=$2")
            .bind(tenant).bind(menus["system:user"]).execute(pool).await?;
        call(&app, &selected, Method::GET, "/api/users", None, StatusCode::FORBIDDEN).await?;
        call(&app, &scoped_session, Method::GET, "/api/users", None, StatusCode::FORBIDDEN).await?;

        // App-context permissions must observe the same cap when the user has a global admin flag.
        let issue = call(&app, &selected, Method::POST, "/api/apps/session-token",
            Some(json!({"appCode":"system"})), StatusCode::CREATED).await?;
        let app_token = issue["accessToken"].as_str().ok_or_else(|| anyhow!("missing app token"))?;
        let context = call(&app, app_token, Method::GET, "/api/apps/system/context", None, StatusCode::OK).await?;
        ensure!(context["permissions"] == json!(["system:organization", "system:role"]),
            "global administrator app context exceeded two-level menu grants");
        sqlx::query("INSERT INTO membership_data_grants(membership_id,application_id,resource_code,action_code,scope_type,id) \
                     SELECT id,$3,'notification','publish','SELF' ,$4 FROM memberships WHERE user_id=$1 AND organization_id=$2")
            .bind(admin).bind(org).bind(app_id).bind(crate::util::uuid7::new_uuid()).execute(pool).await?;
        let publish = json!({"idempotencyKey":"isolation-ungranted-publish","target":{"kind":"USER","userId":admin,"organizationId":org},
            "type":"INFO","title":"Isolation publication","content":"","link":""});
        call(&app, app_token, Method::POST, "/api/apps/system/notifications", Some(publish.clone()), StatusCode::FORBIDDEN).await?;
        grant_menu(pool, tenant, org, menus["notification:publish"]).await?;
        call(&app, app_token, Method::POST, "/api/apps/system/notifications", Some(publish.clone()), StatusCode::OK).await?;
        sqlx::query("DELETE FROM tenant_menus WHERE tenant_id=$1 AND menu_id=$2")
            .bind(tenant).bind(menus["notification:publish"]).execute(pool).await?;
        call(&app, app_token, Method::POST, "/api/apps/system/notifications", Some(publish), StatusCode::FORBIDDEN).await?;
        sqlx::query("DELETE FROM organization_applications WHERE organization_id=$1 AND application_id=$2")
            .bind(org).bind(app_id).execute(pool).await?;
        let revoked = call(&app, &selected, Method::GET, "/api/auth/permissions", None, StatusCode::OK).await?;
        ensure!(revoked["permissions"] == json!([]), "organization app revocation did not cap the next request");
        call(&app, &selected, Method::GET, "/api/tenants/options", None, StatusCode::FORBIDDEN).await?;
        let revoked_menus = call(&app, &selected, Method::GET, &menu_path, None, StatusCode::OK).await?;
        ensure!(revoked_menus["menus"] == json!([]), "organization app revocation left menu data visible");
        call(&app, &selected, Method::GET, &format!("/api/organizations/tree?tenantId={tenant}"), None, StatusCode::FORBIDDEN).await?;
        call(&app, app_token, Method::GET, "/api/apps/system/context", None, StatusCode::UNAUTHORIZED).await?;
        call(&app, &selected, Method::POST, "/api/apps/session-token", Some(json!({"appCode":"system"})), StatusCode::FORBIDDEN).await?;
        sqlx::query("INSERT INTO organization_applications(organization_id,application_id) VALUES($1,$2)")
            .bind(org).bind(app_id).execute(pool).await?;
        sqlx::query("DELETE FROM tenant_applications WHERE tenant_id=$1 AND application_id=$2")
            .bind(tenant).bind(app_id).execute(pool).await?;
        let revoked = call(&app, &selected, Method::GET, "/api/auth/permissions", None, StatusCode::OK).await?;
        ensure!(revoked["permissions"] == json!([]), "tenant app revocation did not cap the next request");
        call(&app, &selected, Method::GET, "/api/roles", None, StatusCode::FORBIDDEN).await?;
        Ok(())
    }.await;
    database.finish(result).await
}

async fn assert_no_management_data(app: &Router, token: &str, app_id: Uuid) -> Result<()> {
    let permissions = call(
        app,
        token,
        Method::GET,
        "/api/auth/permissions",
        None,
        StatusCode::OK,
    )
    .await?;
    ensure!(
        permissions["permissions"] == json!([]),
        "ungranted organization exposed permissions"
    );
    let menus = call(
        app,
        token,
        Method::GET,
        &format!("/api/auth/menus?applicationId={app_id}"),
        None,
        StatusCode::OK,
    )
    .await?;
    ensure!(
        menus["menus"] == json!([]),
        "ungranted organization exposed menus"
    );
    for path in [
        "/api/users",
        "/api/tenants",
        "/api/tenants/options",
        "/api/applications",
    ] {
        call(app, token, Method::GET, path, None, StatusCode::FORBIDDEN).await?;
    }
    let search = call(
        app,
        token,
        Method::GET,
        "/api/search?q=Organization",
        None,
        StatusCode::OK,
    )
    .await?;
    ensure!(
        search == json!({"users":[],"tenants":[],"organizations":[],"roles":[]}),
        "ungranted organization search exposed management data: {search}"
    );
    Ok(())
}

#[tokio::test]
#[ignore = "creates and drops an isolated PostgreSQL database using TEST_DATABASE_URL"]
async fn authorization_isolation_platform_root_and_child_require_direct_org_grants() -> Result<()> {
    let database = Database::create().await?;
    let pool = &database.pool;
    let result = async {
        let tenant: Uuid = sqlx::query_scalar(
            "INSERT INTO tenants(name,code,is_platform,id) VALUES('Organization platform','admin-tenant',true,$1) RETURNING id",
        ).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        let root = organization(pool, tenant, None, "Organization root").await?;
        let child = organization(pool, tenant, Some(root), "Organization child").await?;
        let admin = user(pool, "organization-global-admin", root, true).await?;
        sqlx::query("INSERT INTO memberships(user_id,organization_id,id) VALUES($1,$2,$3)")
            .bind(admin).bind(child).bind(crate::util::uuid7::new_uuid()).execute(pool).await?;
        let application: Uuid = sqlx::query_scalar(
            "INSERT INTO applications(name,code,id) VALUES('Organization system','system',$1) RETURNING id",
        ).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        let mut menus = HashMap::new();
        for permission in ["system:tenant", "system:user", "notification:publish"] {
            let menu: Uuid = sqlx::query_scalar(
                "INSERT INTO menus(application_id,title,permission,type,id) VALUES($1,$2,$2,'MENU',$3) RETURNING id",
            ).bind(application).bind(permission).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
            menus.insert(permission, menu);
        }
        sqlx::query("INSERT INTO tenant_applications(tenant_id,application_id) VALUES($1,$2)")
            .bind(tenant).bind(application).execute(pool).await?;
        for org in [root, child] {
            for menu in menus.values() {
                grant_menu(pool, tenant, org, *menu).await?;
            }
            sqlx::query("INSERT INTO membership_data_grants(membership_id,application_id,resource_code,action_code,scope_type,id) \
                         SELECT id,$3,'notification','publish','SELF' ,$4 FROM memberships WHERE user_id=$1 AND organization_id=$2")
                .bind(admin).bind(org).bind(application).bind(crate::util::uuid7::new_uuid()).execute(pool).await?;
        }
        let config = Config::from_values(&HashMap::from([
            ("APPLICATION_ENVIRONMENT".into(), "development".into()),
            ("DATABASE_URL".into(), "postgres://unused/organization-isolation-test".into()),
            ("JWT_SECRET".into(), SECRET.into()),
        ]))?;
        let app = routes::api_router().with_state(crate::sso_test_fixture::state(pool.clone(), Arc::new(config)));
        let root_session = session(pool, admin, tenant, root).await?;
        let child_session = session(pool, admin, tenant, child).await?;
        let contexts = [(root, root_session), (child, child_session)];

        // Tenant application/menu and organization menu grants are insufficient
        // without the current organization's own application grant, even for a
        // global administrator in the actual platform tenant.
        for (_, token) in &contexts {
            assert_no_management_data(&app, token, application).await?;
            let profile = call(&app, token, Method::GET, "/api/auth/profile", None, StatusCode::OK).await?;
            ensure!(profile["applications"] == json!([]), "organization without app grant exposed an app");
            call(&app, token, Method::POST, "/api/apps/session-token",
                Some(json!({"appCode":"system"})), StatusCode::FORBIDDEN).await?;
        }

        // An application grant alone does not confer any menu or operation.
        let mut app_tokens = HashMap::new();
        for (org, token) in &contexts {
            sqlx::query("DELETE FROM organization_menus WHERE organization_id=$1")
                .bind(org).execute(pool).await?;
            sqlx::query("INSERT INTO organization_applications(organization_id,application_id) VALUES($1,$2)")
                .bind(org).bind(application).execute(pool).await?;
            assert_no_management_data(&app, token, application).await?;
            let issue = call(&app, token, Method::POST, "/api/apps/session-token",
                Some(json!({"appCode":"system"})), StatusCode::CREATED).await?;
            let app_token = issue["accessToken"].as_str().ok_or_else(|| anyhow!("missing app token"))?.to_owned();
            let context = call(&app, &app_token, Method::GET, "/api/apps/system/context", None, StatusCode::OK).await?;
            ensure!(context["permissions"] == json!([]) && context["menus"] == json!([]),
                "platform app context bypassed current organization menu grants");
            let publish = json!({"idempotencyKey":format!("organization-ungranted-{org}"),
                "target":{"kind":"USER","userId":admin,"organizationId":org},
                "type":"INFO","title":"Organization publication","content":"","link":""});
            call(&app, &app_token, Method::POST, "/api/apps/system/notifications",
                Some(publish), StatusCode::FORBIDDEN).await?;
            app_tokens.insert(*org, app_token);
        }

        // Parent grants must not grant child menus implicitly. Grant only the
        // root user menu, confirm the child is denied, then grant the child.
        grant_menu(pool, tenant, root, menus["system:user"]).await?;
        call(&app, &contexts[0].1, Method::GET, "/api/users", None, StatusCode::OK).await?;
        assert_no_management_data(&app, &contexts[1].1, application).await?;
        grant_menu(pool, tenant, child, menus["system:user"]).await?;
        for (org, token) in &contexts {
            call(&app, token, Method::GET, "/api/users", None, StatusCode::OK).await?;
            call(&app, token, Method::GET, "/api/tenants", None, StatusCode::FORBIDDEN).await?;
            let app_token = &app_tokens[org];
            let context = call(&app, app_token, Method::GET, "/api/apps/system/context", None, StatusCode::OK).await?;
            ensure!(context["permissions"] == json!(["system:user"]),
                "app context did not restrict global administrator to granted menu");
            grant_menu(pool, tenant, *org, menus["notification:publish"]).await?;
            let publish = json!({"idempotencyKey":format!("organization-granted-{org}"),
                "target":{"kind":"USER","userId":admin,"organizationId":org},
                "type":"INFO","title":"Organization publication","content":"","link":""});
            call(&app, app_token, Method::POST, "/api/apps/system/notifications",
                Some(publish.clone()), StatusCode::OK).await?;
            sqlx::query("DELETE FROM organization_menus WHERE organization_id=$1 AND menu_id=$2")
                .bind(org).bind(menus["notification:publish"]).execute(pool).await?;
            call(&app, app_token, Method::POST, "/api/apps/system/notifications",
                Some(publish), StatusCode::FORBIDDEN).await?;
            sqlx::query("DELETE FROM organization_applications WHERE organization_id=$1 AND application_id=$2")
                .bind(org).bind(application).execute(pool).await?;
            assert_no_management_data(&app, token, application).await?;
            call(&app, app_token, Method::GET, "/api/apps/system/context", None, StatusCode::UNAUTHORIZED).await?;
            call(&app, token, Method::POST, "/api/apps/session-token",
                Some(json!({"appCode":"system"})), StatusCode::FORBIDDEN).await?;
            if *org == root {
                // An ancestor revocation constrains descendants immediately.
                // Restore its ceiling before testing the child's own grant.
                call(&app, &contexts[1].1, Method::GET, "/api/users", None, StatusCode::FORBIDDEN).await?;
                sqlx::query("INSERT INTO organization_applications(organization_id,application_id) VALUES($1,$2)")
                    .bind(root).bind(application).execute(pool).await?;
                for permission in ["system:user", "notification:publish"] {
                    grant_menu(pool, tenant, root, menus[permission]).await?;
                }
                let reissued = call(&app, &contexts[1].1, Method::POST, "/api/apps/session-token",
                    Some(json!({"appCode":"system"})), StatusCode::CREATED).await?;
                app_tokens.insert(child, reissued["accessToken"].as_str()
                    .ok_or_else(|| anyhow!("missing restored child app token"))?.to_owned());
            }
        }
        Ok(())
    }.await;
    database.finish(result).await
}

// The retired platform OAuth client/device/token management suite is covered
// by canonical identity management permission and command-contract tests.
