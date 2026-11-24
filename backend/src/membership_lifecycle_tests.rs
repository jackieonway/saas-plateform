//! Phase 1 membership contracts on disposable, explicitly authorized PostgreSQL databases.
//! Only IDENTITY_PHASE01_TEST_DATABASE_URL is read; preview settings and .env are never used.
use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, ensure, Result};
use axum::body::{to_bytes, Body};
use axum::extract::ConnectInfo;
use axum::http::{header, Method, Request, StatusCode};
use axum::{middleware, Router};
use serde_json::{json, Value};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

use crate::config::Config;
use crate::util::{jwt, uuid7::new_uuid};

const SECRET: &str = "identity-phase01-isolated-fixture-only";
const MEMBERSHIP_REASON: &str = "Owned Phase 1 membership contract mutation";
static PHONE_SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

struct Database {
    pool: PgPool,
    admin: PgPool,
    name: String,
}

impl Database {
    async fn create(version: i64) -> Result<Self> {
        let url = std::env::var("IDENTITY_PHASE01_TEST_DATABASE_URL")
            .map_err(|_| anyhow!("explicit IDENTITY_PHASE01_TEST_DATABASE_URL is required"))?;
        let options = PgConnectOptions::from_str(&url)
            .map_err(|_| anyhow!("invalid isolated identity database configuration"))?;
        ensure!(
            options.get_database() == Some("postgres"),
            "identity fixture administration must explicitly select postgres"
        );
        let admin = PgPoolOptions::new()
            .max_connections(1)
            .acquire_timeout(Duration::from_secs(10))
            .connect_with(options.clone())
            .await
            .map_err(|_| anyhow!("isolated identity administration connection failed"))?;
        let name = format!("identity_phase01_contract_{}", new_uuid().simple());
        ensure!(
            name.len() <= 63,
            "owned database name exceeds PostgreSQL limit"
        );
        sqlx::query(&format!("CREATE DATABASE \"{name}\""))
            .execute(&admin)
            .await?;
        let pool = match PgPoolOptions::new()
            .max_connections(8)
            .acquire_timeout(Duration::from_secs(10))
            .connect_with(options.database(&name))
            .await
        {
            Ok(pool) => pool,
            Err(_) => {
                let _ = sqlx::query(&format!("DROP DATABASE \"{name}\" WITH (FORCE)"))
                    .execute(&admin)
                    .await;
                return Err(anyhow!("owned identity fixture connection failed"));
            }
        };
        let database = Self { pool, admin, name };
        let migrator = sqlx::migrate::Migrator {
            migrations: std::borrow::Cow::Owned(
                sqlx::migrate!("./migrations")
                    .iter()
                    .filter(|migration| migration.version <= version)
                    .cloned()
                    .collect(),
            ),
            ..sqlx::migrate::Migrator::DEFAULT
        };
        if let Err(error) = migrator.run(&database.pool).await {
            let _ = database.finish(Ok(())).await;
            return Err(error.into());
        }
        Ok(database)
    }

    async fn finish(self, result: Result<()>) -> Result<()> {
        ensure!(
            self.name.starts_with("identity_phase01_contract_")
                && self.name.len() <= 63
                && self
                    .name
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_'),
            "refusing cleanup outside the owned identity fixture"
        );
        let closed = tokio::time::timeout(Duration::from_secs(5), self.pool.close())
            .await
            .is_ok();
        let cleanup = sqlx::query(&format!("DROP DATABASE \"{}\" WITH (FORCE)", self.name))
            .execute(&self.admin)
            .await;
        let closed = closed
            || tokio::time::timeout(Duration::from_secs(5), self.pool.close())
                .await
                .is_ok();
        self.admin.close().await;
        eprintln!(
            "identity_phase01_cleanup database={} assertions_ok={} database_removed={} pool_closed={closed}",
            self.name,
            result.is_ok(),
            cleanup.is_ok()
        );
        result?;
        cleanup?;
        ensure!(closed, "owned identity fixture pool did not close");
        Ok(())
    }
}

fn settings(lifecycle: bool, customer: bool, dual: bool) -> Result<Config> {
    Config::from_values(&HashMap::from([
        ("APP_ENV".into(), "test".into()),
        (
            "DATABASE_URL".into(),
            "postgres://unused/identity-contract".into(),
        ),
        ("JWT_SECRET".into(), SECRET.into()),
        ("MEMBERSHIP_LIFECYCLE_ENABLED".into(), lifecycle.to_string()),
        ("MEMBERSHIP_RELATIONS_ENABLED".into(), lifecycle.to_string()),
        ("CUSTOMER_MEMBERSHIPS_ENABLED".into(), customer.to_string()),
        ("DUAL_MEMBERSHIPS_ENABLED".into(), dual.to_string()),
    ]))
}

fn app(pool: &PgPool, lifecycle: bool, customer: bool, dual: bool) -> Result<Router> {
    let state = crate::sso_test_fixture::state(
        pool.clone(),
        Arc::new(settings(lifecycle, customer, dual)?),
    );
    Ok(crate::routes::api_router()
        .layer(middleware::from_fn_with_state(
            state.clone(),
            crate::observability::observe,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            crate::normalize_client_ip,
        ))
        .with_state(state))
}

struct Reply {
    status: StatusCode,
    body: Value,
    request_id: Uuid,
}

async fn call(app: &Router, token: &str, method: Method, path: &str, body: Value) -> Result<Reply> {
    let mut body = body;
    // Existing contract cases exercise their specific business preconditions.
    // Supply an explicit fixture reason there; reason validation itself uses
    // call_raw so missing and malformed values reach HTTP unchanged.
    if membership_write(&method, path) {
        if let Some(fields) = body.as_object_mut() {
            fields
                .entry("reason")
                .or_insert_with(|| json!(MEMBERSHIP_REASON));
        }
    }
    call_raw(app, token, method, path, body).await
}

fn membership_write(method: &Method, path: &str) -> bool {
    matches!(*method, Method::POST | Method::PUT | Method::DELETE)
        && (path == "/api/memberships" || path.starts_with("/api/memberships/"))
}

async fn call_raw(
    app: &Router,
    token: &str,
    method: Method,
    path: &str,
    body: Value,
) -> Result<Reply> {
    let request_id = new_uuid();
    let request = Request::builder()
        .method(method.clone())
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-request-id", request_id.to_string())
        .extension(ConnectInfo("192.0.2.31:30031".parse::<SocketAddr>()?))
        .body(Body::from(serde_json::to_vec(&body)?))?;
    let response = tokio::time::timeout(Duration::from_secs(25), app.clone().oneshot(request))
        .await
        .map_err(|_| anyhow!("identity API timeout: {method} {path}"))??;
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await?;
    let body =
        serde_json::from_slice(&bytes).unwrap_or_else(|_| json!(String::from_utf8_lossy(&bytes)));
    Ok(Reply {
        status,
        body,
        request_id,
    })
}

fn successful(reply: &Reply) -> Result<Uuid> {
    ensure!(
        reply.status.is_success(),
        "identity API returned {}: {}",
        reply.status,
        reply.body
    );
    let id: Uuid = reply.body["id"]
        .as_str()
        .ok_or_else(|| anyhow!("member DTO lacks id"))?
        .parse()?;
    ensure!(
        crate::util::uuid7::is_uuid_v7(id),
        "member DTO id is not v7"
    );
    for key in [
        "userId",
        "organizationId",
        "memberType",
        "status",
        "identityVersion",
        "updatedAt",
    ] {
        ensure!(!reply.body[key].is_null(), "member DTO lacks {key}");
    }
    Ok(id)
}

async fn user(pool: &PgPool, label: &str, admin: bool) -> Result<Uuid> {
    let id = new_uuid();
    let phone = format!(
        "188{:010}",
        PHONE_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    sqlx::query("INSERT INTO users(id,username,password_hash,is_super_admin,phone) VALUES($1,$2,'owned-fixture-not-a-real-password',$3,$4)")
        .bind(id).bind(label).bind(admin).bind(phone).execute(pool).await?;
    Ok(id)
}

async fn member(pool: &PgPool, user: Uuid, org: Uuid, kind: &str) -> Result<Uuid> {
    let id = new_uuid();
    sqlx::query(
        "INSERT INTO memberships(id,user_id,organization_id,member_type) VALUES($1,$2,$3,$4)",
    )
    .bind(id)
    .bind(user)
    .bind(org)
    .bind(kind)
    .execute(pool)
    .await?;
    Ok(id)
}

async fn tenant(pool: &PgPool, label: &str) -> Result<(Uuid, Uuid)> {
    let id = new_uuid();
    sqlx::query("INSERT INTO tenants(id,name,code,status) VALUES($1,$2,$2,'DISABLED')")
        .bind(id)
        .bind(label)
        .execute(pool)
        .await?;
    let org = organization(pool, id, None, label).await?;
    sqlx::query("UPDATE tenants SET status='ENABLED' WHERE id=$1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok((id, org))
}

async fn organization(
    pool: &PgPool,
    tenant: Uuid,
    parent: Option<Uuid>,
    label: &str,
) -> Result<Uuid> {
    let id = new_uuid();
    sqlx::query("INSERT INTO organizations(id,tenant_id,parent_id,name) VALUES($1,$2,$3,$4)")
        .bind(id)
        .bind(tenant)
        .bind(parent)
        .bind(label)
        .execute(pool)
        .await?;
    Ok(id)
}

async fn session(pool: &PgPool, user: Uuid, tenant: Uuid, org: Uuid) -> Result<(String, Uuid)> {
    let employee: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM memberships WHERE user_id=$1 AND organization_id=$2 AND member_type='EMPLOYEE')")
        .bind(user).bind(org).fetch_one(pool).await?;
    if employee {
        let token = crate::sso_test_fixture::token(pool, user, tenant, org, SECRET).await?;
        let id = jwt::verify(&token, SECRET)?
            .sid
            .ok_or_else(|| anyhow!("fixture omitted session"))?
            .parse()?;
        return Ok((token, id));
    }
    let id =
        crate::sso_test_fixture::session_for_member(pool, user, tenant, org, "CUSTOMER").await?;
    let version = sqlx::query_scalar("SELECT session_version FROM users WHERE id=$1")
        .bind(user)
        .fetch_one(pool)
        .await?;
    let now = chrono::Utc::now().timestamp();
    let token = jwt::sign_internal(
        &jwt::Claims {
            sub: user.to_string(),
            typ: "platform_session".into(),
            tenant: Some(tenant.to_string()),
            org: Some(org.to_string()),
            cid: None,
            scope: None,
            sid: Some(id.to_string()),
            ver: Some(version),
            aud: Some(jwt::PLATFORM_API_AUDIENCE.into()),
            jti: None,
            iat: now,
            exp: now + 3600,
        },
        jwt::InternalUse::PlatformSession,
        SECRET,
    )?;
    Ok((token, id))
}

struct Harness {
    pool: PgPool,
    app: Router,
    tenant: Uuid,
    root: Uuid,
    child: Uuid,
    sibling: Uuid,
    foreign: Uuid,
    actor: Uuid,
    admin: String,
    child_admin: String,
    unprivileged: String,
}

impl Harness {
    async fn create(pool: &PgPool) -> Result<Self> {
        let (tenant, root) = tenant(pool, "identity-scope-a").await?;
        let child = organization(pool, tenant, Some(root), "Identity child").await?;
        let mut fixture_positions = Vec::new();
        for (org, name, code) in [
            (root, "retained disabled employee", "retained"),
            (child, "Employee profile only", "employee"),
            (root, "New employee relationship", "new"),
        ] {
            let id = new_uuid();
            sqlx::query("INSERT INTO positions(id,organization_id,name,code) VALUES($1,$2,$3,$4)")
                .bind(id)
                .bind(org)
                .bind(name)
                .bind(code)
                .execute(pool)
                .await?;
            fixture_positions.push((id, org));
        }
        let sibling = organization(pool, tenant, Some(root), "Identity sibling").await?;
        let (_, foreign) = self::tenant(pool, "identity-scope-b").await?;
        let actor = user(pool, "identity-manager", true).await?;
        let actor_root_member = member(pool, actor, root, "EMPLOYEE").await?;
        let actor_child_member = member(pool, actor, child, "EMPLOYEE").await?;
        let plain = user(pool, "identity-unprivileged", false).await?;
        member(pool, plain, root, "EMPLOYEE").await?;
        let application = new_uuid();
        sqlx::query("INSERT INTO applications(id,name,code,base_path) VALUES($1,'Identity management','system','/micro/system')")
            .bind(application).execute(pool).await?;
        let menu = new_uuid();
        sqlx::query("INSERT INTO menus(id,application_id,title,permission,path) VALUES($1,$2,'Identity members','system:user','/system/users')")
            .bind(menu).bind(application).execute(pool).await?;
        sqlx::query("INSERT INTO tenant_applications(tenant_id,application_id) VALUES($1,$2)")
            .bind(tenant)
            .bind(application)
            .execute(pool)
            .await?;
        sqlx::query("INSERT INTO tenant_menus(tenant_id,menu_id) VALUES($1,$2)")
            .bind(tenant)
            .bind(menu)
            .execute(pool)
            .await?;
        for org in [root, child] {
            sqlx::query("INSERT INTO organization_applications(organization_id,application_id) VALUES($1,$2)")
                .bind(org).bind(application).execute(pool).await?;
            sqlx::query("INSERT INTO organization_menus(organization_id,menu_id) VALUES($1,$2)")
                .bind(org)
                .bind(menu)
                .execute(pool)
                .await?;
        }
        for permission in [
            "system:user:write",
            "system:customer",
            "system:customer:write",
            "system:role:assign",
            "system:role",
        ] {
            let id = new_uuid();
            sqlx::query(
                "INSERT INTO menus(id,application_id,title,permission) VALUES($1,$2,$3,$3)",
            )
            .bind(id)
            .bind(application)
            .bind(permission)
            .execute(pool)
            .await?;
            sqlx::query("INSERT INTO tenant_menus(tenant_id,menu_id) VALUES($1,$2)")
                .bind(tenant)
                .bind(id)
                .execute(pool)
                .await?;
            for org in [root, child] {
                sqlx::query(
                    "INSERT INTO organization_menus(organization_id,menu_id) VALUES($1,$2)",
                )
                .bind(org)
                .bind(id)
                .execute(pool)
                .await?;
            }
        }
        let admin_role = new_uuid();
        sqlx::query(
            "INSERT INTO roles(id,tenant_id,organization_id,name,code) \
             VALUES($1,$2,$3,'Identity fixture administrator','identity-fixture-admin')",
        )
        .bind(admin_role)
        .bind(tenant)
        .bind(root)
        .execute(pool)
        .await?;
        sqlx::query(
            "INSERT INTO role_menus(role_id,menu_id) \
             SELECT $1,id FROM menus WHERE application_id=$2",
        )
        .bind(admin_role)
        .bind(application)
        .execute(pool)
        .await?;
        for (membership, organization) in [(actor_root_member, root), (actor_child_member, child)] {
            sqlx::query(
                "INSERT INTO membership_roles(\
                    id,membership_id,organization_id,tenant_id,role_id,valid_from\
                 ) VALUES($1,$2,$3,$4,$5,now()-interval '1 minute')",
            )
            .bind(new_uuid())
            .bind(membership)
            .bind(organization)
            .bind(tenant)
            .bind(admin_role)
            .execute(pool)
            .await?;
        }
        for (membership, organization, position) in [
            (actor_root_member, root, fixture_positions[0].0),
            (actor_child_member, child, fixture_positions[1].0),
        ] {
            let policy = new_uuid();
            let rules = json!([
                {
                    "resource":"employee-member","action":"read",
                    "allow":{"anyOf":[{"allOf":[{"type":"ORGANIZATION_RELATION","relation":"CURRENT_ORG_SUBTREE"}]}]}
                },
                {
                    "resource":"employee-member","action":"detail",
                    "allow":{"anyOf":[{"allOf":[{"type":"ORGANIZATION_RELATION","relation":"CURRENT_ORG_SUBTREE"}]}]}
                },
                {
                    "resource":"customer-member","action":"read",
                    "allow":{"anyOf":[{"allOf":[{"type":"ORGANIZATION_RELATION","relation":"CURRENT_ORG_SUBTREE"}]}]}
                },
                {
                    "resource":"customer-member","action":"detail",
                    "allow":{"anyOf":[{"allOf":[{"type":"ORGANIZATION_RELATION","relation":"CURRENT_ORG_SUBTREE"}]}]}
                }
            ]);
            sqlx::query(
                "INSERT INTO data_policies(\
                    id,organization_id,application_id,name,code,status,draft_version,published_version,revision,draft\
                 ) VALUES($1,$2,$3,'Identity fixture policy','identity-fixture-policy','ENABLED',1,NULL,1,$4)",
            )
            .bind(policy)
            .bind(organization)
            .bind(application)
            .bind(&rules)
            .execute(pool)
            .await?;
            sqlx::query(
                "INSERT INTO data_policy_revisions(policy_id,version,name,code) \
                 VALUES($1,1,'Identity fixture policy','identity-fixture-policy')",
            )
            .bind(policy)
            .execute(pool)
            .await?;
            for rule in rules.as_array().cloned().unwrap_or_default() {
                sqlx::query(
                    "INSERT INTO data_policy_rules(policy_id,version,resource,action,allow) \
                     VALUES($1,1,$2,$3,$4)",
                )
                .bind(policy)
                .bind(rule["resource"].as_str().unwrap_or_default())
                .bind(rule["action"].as_str().unwrap_or_default())
                .bind(&rule["allow"])
                .execute(pool)
                .await?;
            }
            sqlx::query("UPDATE data_policies SET published_version=1 WHERE id=$1")
                .bind(policy)
                .execute(pool)
                .await?;
            sqlx::query(
                "INSERT INTO position_data_policies(position_id,policy_id,organization_id) \
                 VALUES($1,$2,$3)",
            )
            .bind(position)
            .bind(policy)
            .bind(organization)
            .execute(pool)
            .await?;
            sqlx::query(
                "INSERT INTO membership_position_assignments(\
                    id,membership_id,organization_id,position_id,department_id,status,valid_from\
                 ) VALUES($1,$2,$3,$4,NULL,'ENABLED',now()-interval '1 minute')",
            )
            .bind(new_uuid())
            .bind(membership)
            .bind(organization)
            .bind(position)
            .execute(pool)
            .await?;
        }
        let mut tx = pool.begin().await?;
        crate::database::permissions::initialize_in_tx(&mut tx).await?;
        tx.commit().await?;
        sqlx::raw_sql(
            "CREATE TABLE identity_phase01_audit_fault(enabled boolean NOT NULL); \
            INSERT INTO identity_phase01_audit_fault VALUES(false); \
            CREATE FUNCTION identity_phase01_reject_audit() RETURNS trigger LANGUAGE plpgsql AS $$ \
            BEGIN IF EXISTS(SELECT 1 FROM identity_phase01_audit_fault WHERE enabled) THEN \
              RAISE EXCEPTION 'owned identity audit fault' USING ERRCODE='P0001'; \
            END IF; RETURN NEW; END $$; \
            CREATE TRIGGER identity_phase01_audit_fault BEFORE INSERT ON audit_logs \
            FOR EACH ROW EXECUTE FUNCTION identity_phase01_reject_audit();",
        )
        .execute(pool)
        .await?;
        Ok(Self {
            pool: pool.clone(),
            app: app(pool, true, true, true)?,
            tenant,
            root,
            child,
            sibling,
            foreign,
            actor,
            admin: session(pool, actor, tenant, root).await?.0,
            child_admin: session(pool, actor, tenant, child).await?.0,
            unprivileged: session(pool, plain, tenant, root).await?.0,
        })
    }

    async fn call(&self, method: Method, path: &str, body: Value) -> Result<Reply> {
        let audit_reason = membership_write(&method, path).then(|| {
            body["reason"]
                .as_str()
                .unwrap_or(MEMBERSHIP_REASON)
                .trim()
                .to_string()
        });
        let reply = call(&self.app, &self.admin, method, path, body).await?;
        if reply.status.is_success() {
            if let Some(expected) = audit_reason {
                let reasons: Vec<Option<String>> = sqlx::query_scalar(
                    "SELECT detail::jsonb->>'reason' FROM audit_logs WHERE request_id=$1",
                )
                .bind(reply.request_id)
                .fetch_all(&self.pool)
                .await?;
                ensure!(
                    reasons == vec![Some(expected)],
                    "successful membership mutation lost its real trimmed audit reason"
                );
            }
        }
        Ok(reply)
    }

    async fn create_member(&self, user: Uuid, org: Uuid, kind: &str) -> Result<Reply> {
        self.call(
            Method::POST,
            "/api/memberships",
            json!({
                "userId":user,"organizationId":org,"memberType":kind,
                "accountBindingConfirmed":true,"bindingSource":"owned invitation acceptance fixture"
            }),
        )
        .await
    }

    async fn assign_roles(&self, membership: Uuid, roles: &[Uuid]) -> Result<Reply> {
        let current = self
            .call(
                Method::GET,
                &format!("/api/memberships/{membership}/roles"),
                Value::Null,
            )
            .await?;
        ensure!(
            current.status == StatusCode::OK,
            "role relation read failed"
        );
        let mut items = current.body["items"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for role in roles {
            items.push(json!({
                "id":new_uuid(),
                "roleId":role,
                "status":"ENABLED",
                "validFrom":"2026-01-01T00:00:00Z",
                "validUntil":null
            }));
        }
        let request = json!({
            "expectedVersion":current.body["version"],
            "operationId":new_uuid(),
            "reason":"owned role assignment fixture",
            "items":items
        });
        let target = json!({
            "tenantId":self.tenant,
            "organizationId":self.root,
            "membershipId":membership
        });
        let preview = self
            .call(
                Method::POST,
                "/api/permission-previews",
                json!({"kind":"roles","target":target,"request":request}),
            )
            .await?;
        if preview.status != StatusCode::OK {
            return Ok(preview);
        }
        self.call(
            Method::PUT,
            &format!("/api/memberships/{membership}/roles"),
            preview.body["request"].clone(),
        )
        .await
    }

    async fn snapshot(&self) -> Result<BTreeMap<String, String>> {
        let mut queries = Vec::new();
        for table in [
            "memberships",
            "platform_sessions",
            "platform_session_refresh_tokens",
            "platform_app_capabilities",
            "membership_roles",
            "membership_position_assignments",
            "membership_departments",
            "audit_logs",
        ] {
            queries.push(format!("SELECT '{table}'::text,COALESCE(jsonb_agg(to_jsonb(t) ORDER BY to_jsonb(t)::text),'[]'::jsonb)::text FROM {table} t"));
        }
        let rows: Vec<(String, String)> = sqlx::query_as(&queries.join(" UNION ALL "))
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.into_iter().collect())
    }

    async fn audit_fault(&self, method: Method, path: &str, body: Value) -> Result<()> {
        let before = self.snapshot().await?;
        sqlx::query("UPDATE identity_phase01_audit_fault SET enabled=true")
            .execute(&self.pool)
            .await?;
        let reply = self.call(method, path, body).await;
        sqlx::query("UPDATE identity_phase01_audit_fault SET enabled=false")
            .execute(&self.pool)
            .await?;
        let reply = reply?;
        ensure!(
            reply.status == StatusCode::INTERNAL_SERVER_ERROR,
            "audit rejection returned {}: {}",
            reply.status,
            reply.body
        );
        ensure!(
            self.snapshot().await? == before,
            "audit fault committed a membership or credential change"
        );
        Ok(())
    }
}

async fn db_reject(pool: &PgPool, sql: &str, state: &str) -> Result<()> {
    let mut tx = pool.begin().await?;
    let result = sqlx::query(sql).execute(&mut *tx).await;
    tx.rollback().await?;
    let error = result
        .err()
        .ok_or_else(|| anyhow!("invalid identity DB fixture unexpectedly succeeded"))?;
    ensure!(
        error.as_database_error().and_then(|e| e.code()).as_deref() == Some(state),
        "invalid identity DB fixture returned unexpected SQLSTATE"
    );
    Ok(())
}

async fn uuid_baseline(pool: &PgPool) -> Result<(usize, i64, i64)> {
    let columns: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT table_name,column_name,column_default FROM information_schema.columns \
         WHERE table_schema='public' AND udt_name='uuid' ORDER BY table_name,column_name",
    )
    .fetch_all(pool)
    .await?;
    ensure!(
        columns.len() >= 107,
        "the expected platform UUID schema was not fully examined"
    );
    let mut values = 0;
    for (table, column, default) in &columns {
        ensure!(
            default.is_none(),
            "UUID column {table}.{column} still depends on a generator default"
        );
        ensure!(
            [table, column].iter().all(|name| name
                .bytes()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_')),
            "unexpected UUID schema identifier"
        );
        let (present,invalid): (i64,i64) = sqlx::query_as(&format!(
            "SELECT count(\"{column}\"),count(*) FILTER(WHERE \"{column}\" IS NOT NULL AND NOT public.is_uuid_v7(\"{column}\")) FROM \"{table}\""))
            .fetch_one(pool).await?;
        ensure!(invalid == 0, "invalid system UUID at {table}.{column}");
        values += present;
    }
    let (keys, unvalidated): (i64, i64) = sqlx::query_as(
        "SELECT count(*),count(*) FILTER(WHERE NOT convalidated) FROM pg_constraint c \
         JOIN pg_namespace n ON n.oid=c.connamespace WHERE n.nspname='public' AND contype='f'",
    )
    .fetch_one(pool)
    .await?;
    ensure!(
        keys > 0 && unvalidated == 0,
        "foreign keys were not fully validated"
    );
    let orphaned: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM memberships m \
        LEFT JOIN users u ON u.id=m.user_id LEFT JOIN organizations o ON o.id=m.organization_id \
        WHERE u.id IS NULL OR o.id IS NULL",
    )
    .fetch_one(pool)
    .await?;
    ensure!(
        orphaned == 0,
        "member/organization foreign references are inconsistent"
    );
    db_reject(pool,"INSERT INTO users(id,username,password_hash) VALUES('019a1163-0000-4000-8000-000000000001','negative-v4-subject','fixture')","23514").await?;
    db_reject(pool,"INSERT INTO users(id,username,password_hash) VALUES('019a1163-0000-7000-c000-000000000001','negative-variant-subject','fixture')","23514").await?;
    db_reject(
        pool,
        "INSERT INTO users(username,password_hash) VALUES('negative-implicit-id','fixture')",
        "23502",
    )
    .await?;
    let absent = new_uuid();
    db_reject(
        pool,
        &format!(
            "INSERT INTO memberships(id,user_id,organization_id) VALUES('{}','{absent}','{}')",
            new_uuid(),
            new_uuid()
        ),
        "23503",
    )
    .await?;
    Ok((columns.len(), values, keys))
}

async fn seed_identity_snapshot(pool: &PgPool) -> Result<BTreeMap<String, String>> {
    let tables: Vec<String> = sqlx::query_scalar("SELECT tablename FROM pg_tables WHERE schemaname='public' AND tablename<>'_sqlx_migrations' ORDER BY tablename")
        .fetch_all(pool).await?;
    let mut statements = Vec::new();
    for table in tables {
        ensure!(
            table
                .bytes()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_'),
            "unexpected seed table identifier"
        );
        statements.push(format!("SELECT '{table}'::text,COALESCE(jsonb_agg(to_jsonb(r) ORDER BY to_jsonb(r)::text),'[]'::jsonb)::text FROM \"{table}\" r"));
    }
    let rows: Vec<(String, String)> = sqlx::query_as(&statements.join(" UNION ALL "))
        .fetch_all(pool)
        .await?;
    Ok(rows.into_iter().collect())
}

async fn database_contract(h: &Harness) -> Result<()> {
    let constraints: Vec<String> = sqlx::query_scalar(
        "SELECT conname FROM pg_constraint WHERE conrelid='memberships'::regclass AND contype='u'",
    )
    .fetch_all(&h.pool)
    .await?;
    ensure!(
        !constraints
            .iter()
            .any(|name| name == "memberships_user_id_organization_id_key")
            && constraints
                .iter()
                .any(|name| name == "memberships_user_organization_type_key"),
        "canonical membership uniqueness must bind user, organization and member type"
    );
    let subject = user(&h.pool, "identity-db-contract", false).await?;
    let employee = member(&h.pool, subject, h.root, "EMPLOYEE").await?;
    for change in [
        "member_type='ALIEN'",
        "status='UNKNOWN'",
        "identity_version=0",
        "member_type='CUSTOMER'",
        "user_id=NULL",
        "organization_id=NULL",
    ] {
        db_reject(
            &h.pool,
            &format!("UPDATE memberships SET {change} WHERE id='{employee}'"),
            "23514",
        )
        .await?;
    }
    db_reject(
        &h.pool,
        &format!("UPDATE memberships SET status='DISABLED' WHERE id='{employee}'"),
        "23514",
    )
    .await?;
    let customer = member(&h.pool, subject, h.root, "CUSTOMER").await?;
    ensure!(
        customer != employee,
        "canonical dual identities must have distinct member records"
    );
    db_reject(&h.pool, &format!("INSERT INTO memberships(id,user_id,organization_id,member_type) VALUES('{}','{subject}','{}','CUSTOMER')", new_uuid(), h.root), "23505").await?;
    for (table, key, value) in [
        ("applications", "allowed_member_types", "ARRAY[]::text[]"),
        (
            "applications",
            "allowed_member_types",
            "ARRAY['ALIEN']::text[]",
        ),
        (
            "applications",
            "allowed_member_types",
            "ARRAY['EMPLOYEE','EMPLOYEE']::text[]",
        ),
        ("applications", "access_policy_version", "0"),
    ] {
        db_reject(
            &h.pool,
            &format!("UPDATE {table} SET {key}={value}"),
            "23514",
        )
        .await?;
    }
    let client: Uuid = sqlx::query_scalar("SELECT id FROM auth_clients ORDER BY id LIMIT 1")
        .fetch_one(&h.pool)
        .await?;
    for change in [
        "subject_mode='UNKNOWN'",
        "context_mode='NONE'",
        "allowed_member_types=ARRAY[]::text[]",
        "allowed_member_types=ARRAY['ALIEN']::text[]",
        "policy_version=0",
        "subject_mode='MACHINE'",
    ] {
        db_reject(
            &h.pool,
            &format!("UPDATE auth_clients SET {change} WHERE id='{client}'"),
            "23514",
        )
        .await?;
    }
    eprintln!(
        "identity_phase01 database_constraints=PASS canonical_three_part_membership_key=PASS"
    );
    Ok(())
}

async fn membership_reason_contract(h: &Harness) -> Result<()> {
    let source_user = user(&h.pool, "identity-reason-source", false).await?;
    let source = member(&h.pool, source_user, h.root, "EMPLOYEE").await?;
    let new_user = user(&h.pool, "identity-reason-create", false).await?;
    let operations = [
        (
            Method::POST,
            "/api/memberships".to_string(),
            json!({"userId":new_user,"organizationId":h.root,"memberType":"EMPLOYEE"}),
        ),
        (
            Method::PUT,
            format!("/api/memberships/{source}/status"),
            json!({"status":"DISABLED","expectedIdentityVersion":1}),
        ),
        (
            Method::DELETE,
            format!("/api/memberships/{source}"),
            json!({"expectedIdentityVersion":1}),
        ),
        (
            Method::POST,
            format!("/api/memberships/{source}/second-identity"),
            json!({"memberType":"CUSTOMER","expectedIdentityVersion":1,
                "accountBindingConfirmed":true,"bindingSource":"owned reason fixture"}),
        ),
        (
            Method::POST,
            format!("/api/memberships/{source}/replace-identity"),
            json!({"memberType":"CUSTOMER","expectedIdentityVersion":1,
                "accountBindingConfirmed":true,"bindingSource":"owned reason fixture"}),
        ),
    ];
    let invalid_reasons = [
        ("missing", None),
        ("empty", Some(json!(""))),
        ("whitespace", Some(json!(" \t\u{3000} "))),
        ("over_500_characters", Some(json!("原".repeat(501)))),
        ("internal_control", Some(json!("owned\nreason"))),
        ("null", Some(Value::Null)),
    ];
    for (method, path, base) in operations {
        for (label, reason) in &invalid_reasons {
            let mut body = base.clone();
            if let Some(reason) = reason {
                body["reason"] = reason.clone();
            }
            let before = h.snapshot().await?;
            let reply = call_raw(&h.app, &h.admin, method.clone(), &path, body).await?;
            ensure!(
                reply.status == StatusCode::BAD_REQUEST,
                "{method} {path} accepted {label} membership reason"
            );
            ensure!(
                h.snapshot().await? == before,
                "{method} {path} changed memberships, credentials or audits for {label} reason"
            );
            let audits: i64 =
                sqlx::query_scalar("SELECT count(*) FROM audit_logs WHERE request_id=$1")
                    .bind(reply.request_id)
                    .fetch_one(&h.pool)
                    .await?;
            ensure!(
                audits == 0,
                "invalid reason emitted a successful membership audit"
            );
        }
    }
    let actual_reason = "Accepted invitation reference and verified organization binding";
    let created = h
        .call(
            Method::POST,
            "/api/memberships",
            json!({
                "userId":new_user,"organizationId":h.root,"memberType":"EMPLOYEE",
                "reason":format!("  {actual_reason}\u{3000} ")
            }),
        )
        .await?;
    successful(&created)?;
    let reason: String =
        sqlx::query_scalar("SELECT detail::jsonb->>'reason' FROM audit_logs WHERE request_id=$1")
            .bind(created.request_id)
            .fetch_one(&h.pool)
            .await?;
    ensure!(
        reason == actual_reason,
        "audit recorded an action placeholder or untrimmed reason"
    );
    let boundary_reason = "核".repeat(500);
    let boundary = h
        .call(
            Method::POST,
            "/api/memberships",
            json!({
                "userId":new_user,"organizationId":h.child,"memberType":"EMPLOYEE",
                "reason":boundary_reason
            }),
        )
        .await?;
    successful(&boundary)?;
    eprintln!("identity_phase01 reason_required_all_write_dtos=PASS invalid_reason_no_write_audit=PASS real_trimmed_reason_audit=PASS reason_500_unicode_character_boundary=PASS");
    Ok(())
}

async fn canonical_api_contract(h: &Harness) -> Result<()> {
    let target = user(&h.pool, "identity-api-target", false).await?;
    let disabled = app(&h.pool, false, false, false)?;
    let request = json!({"userId":target,"organizationId":h.root,"memberType":"EMPLOYEE"});
    let reply = call(
        &disabled,
        &h.admin,
        Method::POST,
        "/api/memberships",
        request.clone(),
    )
    .await?;
    ensure!(
        reply.status == StatusCode::FORBIDDEN,
        "lifecycle writes are enabled by default"
    );
    let denied = call(
        &h.app,
        &h.unprivileged,
        Method::POST,
        "/api/memberships",
        request.clone(),
    )
    .await?;
    ensure!(
        denied.status == StatusCode::FORBIDDEN,
        "membership write bypassed system:user"
    );
    for org in [h.sibling, h.foreign] {
        let denied = call(
            &h.app,
            &h.child_admin,
            Method::POST,
            "/api/memberships",
            json!({"userId":target,"organizationId":org,"memberType":"EMPLOYEE"}),
        )
        .await?;
        ensure!(
            denied.status == StatusCode::NOT_FOUND,
            "out-of-scope member creation returned {}",
            denied.status
        );
    }
    let customer_off = app(&h.pool, true, false, false)?;
    let blocked = call(
        &customer_off,
        &h.admin,
        Method::POST,
        "/api/memberships",
        json!({
        "userId":target,"organizationId":h.root,"memberType":"CUSTOMER",
        "accountBindingConfirmed":true,"bindingSource":"owned fixture"}),
    )
    .await?;
    ensure!(
        blocked.status == StatusCode::FORBIDDEN,
        "customer creation ignored default gate"
    );
    for body in [
        json!({"userId":target,"organizationId":h.root}),
        json!({"userId":target,"organizationId":h.root,"memberType":"ALIEN"}),
        json!({"userId":target,"organizationId":h.root,"memberType":"CUSTOMER"}),
        json!({"userId":target,"organizationId":h.root,"memberType":"CUSTOMER","accountBindingConfirmed":true,"bindingSource":""}),
        json!({"userId":target,"organizationId":h.root,"memberType":"CUSTOMER","accountBindingConfirmed":true,"bindingSource":"owned","position":"employee-only"}),
    ] {
        let invalid = h.call(Method::POST, "/api/memberships", body).await?;
        ensure!(
            invalid.status == StatusCode::BAD_REQUEST,
            "invalid explicit membership input returned {}: {}",
            invalid.status,
            invalid.body
        );
    }
    h.audit_fault(Method::POST, "/api/memberships", request.clone())
        .await?;
    let first = h.call(Method::POST, "/api/memberships", request.clone());
    let second = h.call(Method::POST, "/api/memberships", request);
    let (first, second) = tokio::join!(first, second);
    let first = first?;
    let second = second?;
    ensure!((first.status.is_success() && second.status == StatusCode::CONFLICT)
        || (second.status.is_success() && first.status == StatusCode::CONFLICT),
        "concurrent duplicate creation did not deterministically yield one success and one 409: {},{}", first.status,second.status);
    let created = if first.status.is_success() {
        first
    } else {
        second
    };
    let employee = successful(&created)?;
    ensure!(
        created.body["memberType"] == "EMPLOYEE" && created.body["identityVersion"] == 1,
        "create member DTO has incorrect lifecycle defaults"
    );
    let detail_path = format!("/api/memberships/{employee}");
    let detail = h.call(Method::GET, &detail_path, Value::Null).await?;
    ensure!(
        successful(&detail)? == employee,
        "member detail did not locate the precise member ID"
    );
    let denied = call(
        &h.app,
        &h.child_admin,
        Method::GET,
        &detail_path,
        Value::Null,
    )
    .await?;
    ensure!(
        denied.status == StatusCode::NOT_FOUND,
        "member detail escaped the actor's organization subtree"
    );
    let listing = h
        .call(
            Method::GET,
            &format!("/api/memberships?userId={target}&memberType=EMPLOYEE"),
            Value::Null,
        )
        .await?;
    ensure!(
        listing.status == StatusCode::OK
            && listing.body["total"] == 1
            && listing.body["records"][0]["id"] == employee.to_string(),
        "member listing did not apply explicit identity filter"
    );
    for (method, path, body) in [
        (
            Method::PUT,
            format!("{detail_path}/status"),
            json!({"status":"DISABLED","expectedIdentityVersion":1}),
        ),
        (
            Method::DELETE,
            detail_path.clone(),
            json!({"expectedIdentityVersion":1}),
        ),
        (
            Method::POST,
            format!("{detail_path}/second-identity"),
            json!({"memberType":"CUSTOMER","expectedIdentityVersion":1,"accountBindingConfirmed":true,"bindingSource":"owned"}),
        ),
        (
            Method::POST,
            format!("{detail_path}/replace-identity"),
            json!({"memberType":"CUSTOMER","expectedIdentityVersion":1,"accountBindingConfirmed":true,"bindingSource":"owned"}),
        ),
    ] {
        let denied = call(&disabled, &h.admin, method, &path, body).await?;
        ensure!(
            denied.status == StatusCode::FORBIDDEN,
            "a lifecycle mutation bypassed the default disabled gate"
        );
    }
    let second_identity = h.create_member(target, h.root, "CUSTOMER").await?;
    ensure!(
        successful(&second_identity)? != employee
            && second_identity.body["memberType"] == "CUSTOMER",
        "canonical schema must admit a distinct customer member when both creation gates are open"
    );
    let default_second = call(&customer_off,&h.admin,Method::POST,&format!("/api/memberships/{employee}/second-identity"),json!({"memberType":"CUSTOMER","expectedIdentityVersion":1,"accountBindingConfirmed":true,"bindingSource":"owned"})).await?;
    ensure!(
        default_second.status == StatusCode::FORBIDDEN,
        "second identity ignored creation gates"
    );
    let (_, sid) = session(&h.pool, target, h.tenant, h.root).await?;
    let status_path = format!("/api/memberships/{employee}/status");
    h.audit_fault(
        Method::PUT,
        &status_path,
        json!({"status":"DISABLED","expectedIdentityVersion":1}),
    )
    .await?;
    let changed = h
        .call(
            Method::PUT,
            &status_path,
            json!({"status":"DISABLED","expectedIdentityVersion":1}),
        )
        .await?;
    ensure!(
        successful(&changed)? == employee
            && changed.body["identityVersion"] == 2
            && changed.body["status"] == "DISABLED",
        "disable did not bump member version"
    );
    let revoked: bool =
        sqlx::query_scalar("SELECT revoked_at IS NOT NULL FROM platform_sessions WHERE id=$1")
            .bind(sid)
            .fetch_one(&h.pool)
            .await?;
    ensure!(
        revoked,
        "employee status change retained old platform session"
    );
    let stale = h
        .call(
            Method::PUT,
            &status_path,
            json!({"status":"ENABLED","expectedIdentityVersion":1}),
        )
        .await?;
    ensure!(
        stale.status == StatusCode::CONFLICT,
        "stale status version did not return 409"
    );
    let audits: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_logs WHERE request_id=$1")
        .bind(stale.request_id)
        .fetch_one(&h.pool)
        .await?;
    ensure!(
        audits == 0,
        "rejected stale mutation emitted a success audit"
    );
    let bulk = h
        .call(
            Method::PUT,
            &format!("/api/users/{target}/memberships"),
            json!({"items":[{"organizationId":h.root,"position":"retained disabled employee"}]}),
        )
        .await?;
    ensure!(
        bulk.status == StatusCode::NOT_FOUND,
        "retired employee bulk update returned {}",
        bulk.status
    );
    let stored: (String, i64) =
        sqlx::query_as("SELECT status,identity_version FROM memberships WHERE id=$1")
            .bind(employee)
            .fetch_one(&h.pool)
            .await?;
    ensure!(
        stored == ("DISABLED".into(), 2),
        "retired employee bulk update silently reenabled or replaced employee"
    );
    let deletion = format!("/api/memberships/{employee}");
    let missing_version = h.call(Method::DELETE, &deletion, json!({})).await?;
    ensure!(
        missing_version.status == StatusCode::BAD_REQUEST,
        "delete accepted a missing expected version"
    );
    h.audit_fault(
        Method::DELETE,
        &deletion,
        json!({"expectedIdentityVersion":2}),
    )
    .await?;
    let removed = h
        .call(
            Method::DELETE,
            &deletion,
            json!({"expectedIdentityVersion":2}),
        )
        .await?;
    ensure!(
        removed.status.is_success(),
        "explicit employee removal failed: {}",
        removed.body
    );
    eprintln!("identity_phase01 lifecycle_gates_scope_concurrency=PASS status_audit_rollback=PASS legacy_disabled_employee=PASS");
    Ok(())
}

async fn target_schema_contract(h: &Harness) -> Result<()> {
    // The canonical fresh-install schema already admits both identity types.
    let subject = user(&h.pool, "identity-dual-subject", false).await?;
    let employee = successful(&h.create_member(subject, h.child, "EMPLOYEE").await?)?;
    let second_path = format!("/api/memberships/{employee}/second-identity");
    let second_body = json!({"memberType":"CUSTOMER","expectedIdentityVersion":1,
        "accountBindingConfirmed":true,"bindingSource":"owned customer invitation fixture"});
    h.audit_fault(Method::POST, &second_path, second_body.clone())
        .await?;
    let added = h
        .call(Method::POST, &second_path, second_body.clone())
        .await?;
    let customer = successful(&added)?;
    ensure!(
        customer != employee && added.body["memberType"] == "CUSTOMER",
        "second identity reused employee row"
    );
    let legacy_relation_columns:i64=sqlx::query_scalar("SELECT count(*) FROM information_schema.columns WHERE table_schema='public' AND table_name='memberships' AND column_name IN ('department_id','position')").fetch_one(&h.pool).await?;
    ensure!(
        legacy_relation_columns == 0,
        "legacy member relation columns still exist"
    );
    let source: (String, i64) =
        sqlx::query_as("SELECT status,identity_version FROM memberships WHERE id=$1")
            .bind(employee)
            .fetch_one(&h.pool)
            .await?;
    ensure!(
        source == ("ENABLED".into(), 1),
        "adding a second identity changed source employee"
    );
    let no_target_version = h
        .call(Method::POST, &second_path, second_body.clone())
        .await?;
    ensure!(
        no_target_version.status == StatusCode::BAD_REQUEST,
        "existing target reuse accepted no target generation"
    );
    let mut reuse = second_body.clone();
    reuse["expectedTargetIdentityVersion"] = json!(1);
    let reused = h.call(Method::POST, &second_path, reuse.clone()).await?;
    ensure!(
        successful(&reused)? == customer,
        "target reuse allocated a duplicate membership"
    );
    let disabled = h
        .call(
            Method::PUT,
            &format!("/api/memberships/{customer}/status"),
            json!({"status":"DISABLED","expectedIdentityVersion":1}),
        )
        .await?;
    successful(&disabled)?;
    reuse["expectedTargetIdentityVersion"] = json!(2);
    let denied = h.call(Method::POST, &second_path, reuse.clone()).await?;
    ensure!(
        denied.status == StatusCode::CONFLICT,
        "disabled target was implicitly restored"
    );
    reuse["enableTarget"] = json!(true);
    reuse["expectedTargetIdentityVersion"] = json!(1);
    let stale = h.call(Method::POST, &second_path, reuse.clone()).await?;
    ensure!(
        stale.status == StatusCode::CONFLICT,
        "stale disabled target generation was accepted"
    );
    reuse["expectedTargetIdentityVersion"] = json!(2);
    h.audit_fault(Method::POST, &second_path, reuse.clone())
        .await?;
    let enabled = h.call(Method::POST, &second_path, reuse).await?;
    ensure!(
        successful(&enabled)? == customer
            && enabled.body["identityVersion"] == 3
            && enabled.body["status"] == "ENABLED",
        "explicit target enable lost ID or version"
    );
    let (_, employee_sid) = session(&h.pool, subject, h.tenant, h.child).await?;
    let bulk_path = format!("/api/users/{subject}/memberships");
    let before_customer: String =
        sqlx::query_scalar("SELECT to_jsonb(m)::text FROM memberships m WHERE id=$1")
            .bind(customer)
            .fetch_one(&h.pool)
            .await?;
    let bulk = h
        .call(
            Method::PUT,
            &bulk_path,
            json!({"items":[{"organizationId":h.child,"position":"Employee profile only"}]}),
        )
        .await?;
    ensure!(
        bulk.status == StatusCode::NOT_FOUND,
        "retired dual-row bulk update returned {}",
        bulk.status
    );
    let after_customer: String =
        sqlx::query_scalar("SELECT to_jsonb(m)::text FROM memberships m WHERE id=$1")
            .bind(customer)
            .fetch_one(&h.pool)
            .await?;
    ensure!(
        before_customer == after_customer,
        "retired employee bulk update changed customer row"
    );
    let removed = h
        .call(
            Method::DELETE,
            &format!("/api/memberships/{customer}"),
            json!({"expectedIdentityVersion":3}),
        )
        .await?;
    ensure!(
        removed.status.is_success(),
        "customer removal failed: {}",
        removed.body
    );
    let employee_live: bool =
        sqlx::query_scalar("SELECT revoked_at IS NULL FROM platform_sessions WHERE id=$1")
            .bind(employee_sid)
            .fetch_one(&h.pool)
            .await?;
    ensure!(
        employee_live,
        "customer deletion revoked the same-organization employee session"
    );
    let readded = h
        .call(Method::POST, &second_path, second_body.clone())
        .await?;
    let replacement_target = successful(&readded)?;
    let replace_path = format!("/api/memberships/{employee}/replace-identity");
    let replace = json!({"memberType":"CUSTOMER","expectedIdentityVersion":1,"expectedTargetIdentityVersion":1,
        "accountBindingConfirmed":true,"bindingSource":"owned explicit replacement fixture"});
    let other_employee = successful(&h.create_member(subject, h.sibling, "EMPLOYEE").await?)?;
    let (_, other_session) = session(&h.pool, subject, h.tenant, h.sibling).await?;
    let ancestor_role = new_uuid();
    let departed_role = new_uuid();
    let ancestor_membership = member(&h.pool, subject, h.root, "EMPLOYEE").await?;
    for (role, org) in [(ancestor_role, h.root), (departed_role, h.child)] {
        sqlx::query("INSERT INTO roles(id,tenant_id,organization_id,name) VALUES($1,$2,$3,'Replacement role fixture')")
            .bind(role).bind(h.tenant).bind(org).execute(&h.pool).await?;
        sqlx::query("INSERT INTO membership_roles(id,membership_id,organization_id,tenant_id,role_id,valid_from) VALUES($1,$2,$3,$4,$5,now()-interval '1 minute')")
            .bind(new_uuid())
            .bind(if org == h.root {
                ancestor_membership
            } else {
                employee
            })
            .bind(org)
            .bind(h.tenant)
            .bind(role)
            .execute(&h.pool)
            .await?;
    }
    h.audit_fault(Method::POST, &replace_path, replace.clone())
        .await?;
    let replaced = h.call(Method::POST, &replace_path, replace).await?;
    ensure!(
        successful(&replaced)? == replacement_target,
        "replacement did not reuse existing customer row"
    );
    let source: (String, i64, String) =
        sqlx::query_as("SELECT status,identity_version,member_type FROM memberships WHERE id=$1")
            .bind(employee)
            .fetch_one(&h.pool)
            .await?;
    ensure!(
        source == ("DISABLED".into(), 2, "EMPLOYEE".into()),
        "replacement mutated source type or omitted source disable/version"
    );
    let roles: Vec<Uuid> =
        sqlx::query_scalar("SELECT role_id FROM membership_roles WHERE membership_id=ANY($1) AND role_id=ANY($2) ORDER BY role_id")
            .bind(vec![ancestor_membership, employee])
            .bind(vec![ancestor_role, departed_role])
            .fetch_all(&h.pool)
            .await?;
    ensure!(
        roles == vec![ancestor_role, departed_role],
        "identity replacement changed canonical role relations"
    );
    let other_roles: Vec<Uuid> =
        sqlx::query_scalar("SELECT role_id FROM membership_roles WHERE membership_id=$1")
            .bind(other_employee)
            .fetch_all(&h.pool)
            .await?;
    ensure!(
        other_roles.is_empty(),
        "identity replacement changed another member's role relations"
    );
    let other_live: bool =
        sqlx::query_scalar("SELECT revoked_at IS NULL FROM platform_sessions WHERE id=$1")
            .bind(other_session)
            .fetch_one(&h.pool)
            .await?;
    ensure!(
        other_live,
        "replacement revoked another organization's employee session"
    );

    let only_customer = user(&h.pool, "identity-customer-only", false).await?;
    let customer_id = member(&h.pool, only_customer, h.root, "CUSTOMER").await?;
    let old_path = format!("/api/users/{only_customer}/memberships");
    let old_body =
        json!({"items":[{"organizationId":h.root,"position":"New employee relationship"}]});
    let closed = app(&h.pool, true, true, false)?;
    let denied = call(&closed, &h.admin, Method::PUT, &old_path, old_body.clone()).await?;
    ensure!(
        denied.status == StatusCode::NOT_FOUND,
        "retired bulk creation returned {}",
        denied.status
    );
    let allowed = h.call(Method::PUT, &old_path, old_body).await?;
    ensure!(
        allowed.status == StatusCode::NOT_FOUND,
        "retired customer-only employee addition returned {}",
        allowed.status
    );
    let rows: Vec<(Uuid,String)> = sqlx::query_as("SELECT id,member_type FROM memberships WHERE user_id=$1 AND organization_id=$2 ORDER BY member_type")
        .bind(only_customer).bind(h.root).fetch_all(&h.pool).await?;
    ensure!(
        rows == vec![(customer_id, "CUSTOMER".to_owned())],
        "retired employee addition changed customer identity"
    );
    let emptied = h.call(Method::PUT, &old_path, json!({"items":[]})).await?;
    ensure!(
        emptied.status == StatusCode::NOT_FOUND,
        "retired employee removal returned {}",
        emptied.status
    );
    let remaining: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM memberships WHERE user_id=$1 AND organization_id=$2")
            .bind(only_customer)
            .bind(h.root)
            .fetch_all(&h.pool)
            .await?;
    ensure!(
        remaining == vec![customer_id],
        "legacy employee removal deleted customer identity"
    );
    let injected = h
        .call(
            Method::PUT,
            &old_path,
            json!({"items":[{"organizationId":h.root,"memberType":"CUSTOMER","status":"ENABLED"}]}),
        )
        .await?;
    ensure!(
        injected.status == StatusCode::NOT_FOUND,
        "retired untyped DTO returned {}",
        injected.status
    );
    eprintln!("identity_phase01 target_fixture_second_replace_reuse=PASS customer_delete_keeps_employee_session=PASS legacy_bulk_dual=PASS");
    Ok(())
}

// Customer relationships cannot supply the employee source required by the
// platform. The positive branch is a canonical SSO-derived internal session.
async fn customer_employee_source_isolation(h: &Harness) -> Result<()> {
    let subject = user(&h.pool, "identity-source-isolation-subject", false).await?;
    member(&h.pool, subject, h.root, "CUSTOMER").await?;
    let (customer, _) = session(&h.pool, subject, h.tenant, h.root).await?;
    ensure!(
        call(
            &h.app,
            &customer,
            Method::GET,
            "/api/memberships",
            Value::Null
        )
        .await?
        .status
            == StatusCode::UNAUTHORIZED,
        "customer relationship supplied employee authority"
    );
    let employee = successful(&h.create_member(subject, h.root, "EMPLOYEE").await?)?;
    let (token, sid) = session(&h.pool, subject, h.tenant, h.root).await?;
    ensure!(
        sqlx::query_scalar::<_, bool>("SELECT platform_session_active($1)")
            .bind(sid)
            .fetch_one(&h.pool)
            .await?,
        "canonical employee source fixture is not active"
    );
    let disabled = h
        .call(
            Method::PUT,
            &format!("/api/memberships/{employee}/status"),
            json!({"status":"DISABLED","expectedIdentityVersion":1}),
        )
        .await?;
    successful(&disabled)?;
    ensure!(
        !sqlx::query_scalar::<_, bool>("SELECT platform_session_active($1)")
            .bind(sid)
            .fetch_one(&h.pool)
            .await?,
        "disabled employee source remained active"
    );
    ensure!(
        call(&h.app, &token, Method::GET, "/api/memberships", Value::Null)
            .await?
            .status
            == StatusCode::UNAUTHORIZED,
        "customer relationship replaced a disabled employee source"
    );
    Ok(())
}

#[tokio::test]
#[ignore = "creates and drops identity_phase01_* databases via explicit IDENTITY_PHASE01_TEST_DATABASE_URL"]
async fn membership_lifecycle_phase01_contract_matrix() -> Result<()> {
    let database = Database::create(i64::MAX).await?;
    let result = async {
        let harness = Harness::create(&database.pool).await?;
        database_contract(&harness).await?;
        membership_reason_contract(&harness).await?;
        canonical_api_contract(&harness).await?;
        target_schema_contract(&harness).await?;
        customer_employee_source_isolation(&harness).await?;
        Ok(())
    }
    .await;
    database.finish(result).await
}

/// 对同一真实员工会话逐步授予不同能力，验证目录过滤和危险动作不会随菜单读取权限开启。
#[tokio::test]
#[ignore = "creates and drops identity_phase01_* databases via explicit IDENTITY_PHASE01_TEST_DATABASE_URL"]
async fn member_management_permissions_are_separated_by_identity_and_action() -> Result<()> {
    let database = Database::create(i64::MAX).await?;
    let result = async {
        let h = Harness::create(&database.pool).await?;
        let application: Uuid = sqlx::query_scalar("SELECT id FROM applications WHERE code='system'")
            .fetch_one(&h.pool).await?;
        let menu: Uuid = sqlx::query_scalar("SELECT id FROM menus WHERE permission='system:user'")
            .fetch_one(&h.pool).await?;
        sqlx::query("DELETE FROM organization_menus WHERE organization_id=$1 AND menu_id<>$2")
            .bind(h.root).bind(menu).execute(&h.pool).await?;
        sqlx::query("UPDATE menus SET permission='system:customer',path='/system/customers' WHERE id=$1")
            .bind(menu).execute(&h.pool).await?;
        let customer = user(&h.pool, "isolated-customer", false).await?;
        let employee = user(&h.pool, "isolated-employee", false).await?;
        let customer_member = member(&h.pool, customer, h.root, "CUSTOMER").await?;
        let employee_member = member(&h.pool, employee, h.root, "EMPLOYEE").await?;
        let capabilities = h.call(Method::GET, "/api/memberships/capabilities", json!(null)).await?;
        ensure!(capabilities.status == StatusCode::OK, "capability query failed: {}", capabilities.body);
        ensure!(capabilities.body["customer"]["canRead"] == true && capabilities.body["employee"]["canRead"] == false);
        ensure!(capabilities.body["customer"]["canWrite"] == false && capabilities.body["canAssignRoles"] == false);
        for path in ["/api/users?memberType=EMPLOYEE", "/api/memberships?memberType=EMPLOYEE"] {
            let reply = h.call(Method::GET, path, json!(null)).await?;
            ensure!(reply.status == StatusCode::FORBIDDEN, "customer reader crossed employee directory: {path}");
        }
        let members = h.call(Method::GET, "/api/memberships", json!(null)).await?;
        ensure!(members.status == StatusCode::OK && members.body["total"] == 1);
        ensure!(members.body["records"][0]["id"] == customer_member.to_string());
        for field in ["username", "realName", "phone", "email"] {
            ensure!(members.body["records"][0][field].is_string(), "member display field missing: {field}");
        }
        let directory = h.call(Method::GET, "/api/users", json!(null)).await?;
        ensure!(directory.status == StatusCode::OK && directory.body["total"] == 1);
        ensure!(directory.body["records"][0]["id"] == customer.to_string());
        let empty = h.call(Method::GET, &format!("/api/users?userId={employee}"), json!(null)).await?;
        ensure!(empty.status == StatusCode::OK && empty.body["total"] == 0);
        let detail = h.call(Method::GET, &format!("/api/memberships/{customer_member}"), json!(null)).await?;
        ensure!(detail.status == StatusCode::OK);
        let denied_detail = h.call(Method::GET, &format!("/api/memberships/{employee_member}"), json!(null)).await?;
        ensure!(denied_detail.status == StatusCode::NOT_FOUND);

        let target = user(&h.pool, "member-permission-create-target", false).await?;
        sqlx::query("UPDATE users SET phone='13800000123' WHERE id=$1").bind(target).execute(&h.pool).await?;
        let denied = h.create_member(target, h.root, "CUSTOMER").await?;
        ensure!(denied.status == StatusCode::FORBIDDEN, "customer read implicitly granted write");
        let write_menu = new_uuid();
        sqlx::query("INSERT INTO menus(id,application_id,title,permission,type,parent_id) VALUES($1,$2,'维护客户','system:customer:write','BUTTON',$3)")
            .bind(write_menu).bind(application).bind(menu).execute(&h.pool).await?;
        sqlx::query("INSERT INTO tenant_menus(tenant_id,menu_id) VALUES($1,$2)")
            .bind(h.tenant).bind(write_menu).execute(&h.pool).await?;
        sqlx::query("INSERT INTO organization_menus(organization_id,menu_id) VALUES($1,$2)")
            .bind(h.root).bind(write_menu).execute(&h.pool).await?;
        let admin_role: Uuid = sqlx::query_scalar(
            "SELECT id FROM roles WHERE tenant_id=$1 AND code='identity-fixture-admin'",
        )
        .bind(h.tenant)
        .fetch_one(&h.pool)
        .await?;
        sqlx::query("INSERT INTO role_menus(role_id,menu_id) VALUES($1,$2) ON CONFLICT DO NOTHING")
            .bind(admin_role)
            .bind(write_menu)
            .execute(&h.pool)
            .await?;
        let mut tx = h.pool.begin().await?;
        crate::database::permissions::initialize_in_tx(&mut tx).await?;
        tx.commit().await?;
        let denied = h.create_member(target, h.root, "EMPLOYEE").await?;
        ensure!(denied.status == StatusCode::FORBIDDEN, "customer write crossed employee identity");
        let denied_status = h.call(Method::PUT, &format!("/api/memberships/{employee_member}/status"),
            json!({"expectedIdentityVersion":1,"status":"DISABLED"})).await?;
        ensure!(denied_status.status == StatusCode::FORBIDDEN, "customer writer mutated an employee by ID");
        let created = h.create_member(target, h.root, "CUSTOMER").await?;
        successful(&created)?;
        ensure!(created.body["phone"] == "13800000123");
        let audit: Value = sqlx::query_scalar("SELECT detail::jsonb FROM audit_logs WHERE request_id=$1")
            .bind(created.request_id).fetch_one(&h.pool).await?;
        ensure!(!audit.to_string().contains("13800000123"), "display contacts leaked into durable membership audit");
        let keyword = h.call(Method::GET, "/api/memberships?keyword=13800000123", json!(null)).await?;
        ensure!(keyword.status == StatusCode::OK && keyword.body["total"] == 1);

        // Switch to employee read only: neither global account writes nor role assignment follow it.
        sqlx::query("UPDATE menus SET permission='system:user',path='/system/users' WHERE id=$1")
            .bind(menu).execute(&h.pool).await?;
        sqlx::query("DELETE FROM organization_menus WHERE organization_id=$1 AND menu_id=$2")
            .bind(h.root).bind(write_menu).execute(&h.pool).await?;
        for (method, path, body) in [
            (Method::PUT, format!("/api/users/{employee}"), json!({"realName":"unauthorized"})),
            (Method::PUT, format!("/api/users/{employee}/status"), json!({"status":"DISABLED"})),
            (Method::PUT, format!("/api/users/{employee}/roles"), json!({"items":[]})),
            (Method::POST, format!("/api/users/{employee}/reset-password"), json!({"newPassword":"Safe-test-password-123!"})),
        ] {
            let denied = h.call(method, &path, body).await?;
            let expected = if path.ends_with("/roles") {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::FORBIDDEN
            };
            ensure!(denied.status == expected, "retired or unauthorized action returned wrong status for {path}: {}", denied.body);
        }
        let role_admin_menu: Uuid = sqlx::query_scalar(
            "SELECT id FROM menus WHERE permission='system:role:assign'",
        )
        .fetch_one(&h.pool)
        .await?;
        sqlx::query("INSERT INTO organization_menus(organization_id,menu_id) VALUES($1,$2)")
            .bind(h.root)
            .bind(role_admin_menu)
            .execute(&h.pool)
            .await?;
        let admin_role: Uuid = sqlx::query_scalar(
            "SELECT id FROM roles WHERE tenant_id=$1 AND code='identity-fixture-admin'",
        )
        .bind(h.tenant)
        .fetch_one(&h.pool)
        .await?;
        sqlx::query("INSERT INTO role_menus(role_id,menu_id) VALUES($1,$2) ON CONFLICT DO NOTHING")
            .bind(admin_role)
            .bind(role_admin_menu)
            .execute(&h.pool)
            .await?;
        let role_read_menu: Uuid = sqlx::query_scalar(
            "SELECT id FROM menus WHERE permission='system:role'",
        )
        .fetch_one(&h.pool)
        .await?;
        sqlx::query("INSERT INTO role_menus(role_id,menu_id) VALUES($1,$2) ON CONFLICT DO NOTHING")
            .bind(admin_role)
            .bind(role_read_menu)
            .execute(&h.pool)
            .await?;
        let mut tx = h.pool.begin().await?;
        crate::database::permissions::initialize_in_tx(&mut tx).await?;
        tx.commit().await?;
        let denied = h.create_member(target, h.root, "EMPLOYEE").await?;
        ensure!(denied.status == StatusCode::FORBIDDEN);
        let unchanged: String = sqlx::query_scalar("SELECT status FROM users WHERE id=$1")
            .bind(employee).fetch_one(&h.pool).await?;
        ensure!(unchanged == "ENABLED");

        let assign_menu = new_uuid();
        sqlx::query("INSERT INTO menus(id,application_id,title,permission) VALUES($1,$2,'分配员工角色','system:role:assign')")
            .bind(assign_menu).bind(application).execute(&h.pool).await?;
        sqlx::query("INSERT INTO tenant_menus(tenant_id,menu_id) VALUES($1,$2)")
            .bind(h.tenant).bind(assign_menu).execute(&h.pool).await?;
        sqlx::query("INSERT INTO organization_menus(organization_id,menu_id) VALUES($1,$2)")
            .bind(h.root).bind(assign_menu).execute(&h.pool).await?;
        let role_menu: Uuid = sqlx::query_scalar(
            "SELECT id FROM menus WHERE permission='system:role'",
        )
        .fetch_one(&h.pool)
        .await?;
        sqlx::query("INSERT INTO organization_menus(organization_id,menu_id) VALUES($1,$2)")
            .bind(h.root)
            .bind(role_menu)
            .execute(&h.pool)
            .await?;
        let mut tx = h.pool.begin().await?;
        crate::database::permissions::initialize_in_tx(&mut tx).await?;
        tx.commit().await?;
        let admin_role: Uuid = sqlx::query_scalar(
            "SELECT id FROM roles WHERE tenant_id=$1 AND code='identity-fixture-admin'",
        )
        .bind(h.tenant)
        .fetch_one(&h.pool)
        .await?;
        sqlx::query("INSERT INTO role_menus(role_id,menu_id) VALUES($1,$2)")
            .bind(admin_role)
            .bind(assign_menu)
            .execute(&h.pool)
            .await?;
        let ordinary_role = new_uuid();
        let built_in_role = new_uuid();
        let excessive_role = new_uuid();
        for (id, name, builtin) in [
            (ordinary_role, "可委派普通角色", false),
            (built_in_role, "内置管理角色", true),
            (excessive_role, "含未获授客户写入权限", false),
        ] {
            sqlx::query("INSERT INTO roles(id,name,code,organization_id,tenant_id,built_in) VALUES($1,$2,$3,$4,$5,$6)")
                .bind(id).bind(name).bind(id.to_string()).bind(h.root).bind(h.tenant).bind(builtin)
                .execute(&h.pool).await?;
        }
        sqlx::query("INSERT INTO role_menus(role_id,menu_id) VALUES($1,$2)")
            .bind(excessive_role).bind(write_menu).execute(&h.pool).await?;
        let retired = h.call(Method::PUT, &format!("/api/users/{employee}/roles"),
            json!({"items":[{"roleId":ordinary_role,"organizationId":h.root}]})).await?;
        ensure!(retired.status == StatusCode::NOT_FOUND, "retired role endpoint returned {}", retired.status);
        let allowed = h.assign_roles(employee_member, &[ordinary_role]).await?;
        ensure!(allowed.status == StatusCode::OK, "authorized delegation failed: {}", allowed.body);
        let actor_member: Uuid = sqlx::query_scalar(
            "SELECT id FROM memberships WHERE user_id=$1 AND organization_id=$2 AND member_type='EMPLOYEE'",
        )
        .bind(h.actor)
        .bind(h.root)
        .fetch_one(&h.pool)
        .await?;
        let self_escalation = h.assign_roles(actor_member, &[ordinary_role]).await?;
        ensure!(self_escalation.status == StatusCode::FORBIDDEN, "non-platform actor assigned a new role to self");
        for role in [built_in_role, excessive_role] {
            let denied = h.assign_roles(employee_member, &[role]).await?;
            ensure!(denied.status == StatusCode::FORBIDDEN, "existing role masked an excessive newly assigned role: {}", denied.body);
        }
        let retained: Vec<Uuid> = sqlx::query_scalar("SELECT role_id FROM membership_roles WHERE membership_id=$1 ORDER BY role_id")
            .bind(employee_member).fetch_all(&h.pool).await?;
        ensure!(retained == vec![ordinary_role], "rejected delegation changed existing assignments");
        Ok(())
    }.await;
    database.finish(result).await
}

#[tokio::test]
#[ignore = "fresh full migration plus real seed and UUID checks on an owned identity_phase01_* database"]
async fn membership_lifecycle_phase01_fresh_install_seed_v7() -> Result<()> {
    let database = Database::create(i64::MAX).await?;
    let result = async {
        let initial_credentials: i64 = sqlx::query_scalar("SELECT (SELECT count(*) FROM platform_sessions)+(SELECT count(*) FROM platform_app_capabilities)+(SELECT count(*) FROM auth_grants)+(SELECT count(*) FROM auth_authorization_codes)")
            .fetch_one(&database.pool).await?;
        ensure!(initial_credentials == 0,"fresh schema contains issued credentials");
        crate::seed::run(&database.pool).await?;
        let subjects: i64 = sqlx::query_scalar("SELECT count(*) FROM users").fetch_one(&database.pool).await?;
        ensure!(subjects > 0,"real seed did not initialize account fixtures");
        let baseline = uuid_baseline(&database.pool).await?;
        let before = seed_identity_snapshot(&database.pool).await?;
        crate::seed::run(&database.pool).await?;
        ensure!(before == seed_identity_snapshot(&database.pool).await?,"restarted seed changed IDs, grants or other persisted fixture state");
        let unsafe_members: i64 = sqlx::query_scalar("SELECT count(*) FROM memberships WHERE member_type<>'EMPLOYEE' OR status<>'ENABLED' OR identity_version<>1")
            .fetch_one(&database.pool).await?;
        let unsafe_policies: i64 = sqlx::query_scalar("SELECT count(*) FROM applications WHERE allowed_member_types<>ARRAY['EMPLOYEE']::text[]")
            .fetch_one(&database.pool).await?;
        ensure!(unsafe_members == 0 && unsafe_policies == 0,"seed widened customer or client admission");
        db_reject(&database.pool,&format!("INSERT INTO users(id,username,password_hash) VALUES('{}','admin','fixture')",new_uuid()),"23505").await?;
        eprintln!("identity_phase01 fresh_full_install_seed=PASS seed_restart_idempotency=PASS uuid_columns={} uuid_values={} uuid_defaults=0 foreign_keys={} subjects={subjects}",baseline.0,baseline.1,baseline.2);
        Ok(())
    }.await;
    database.finish(result).await
}

async fn wait_for_identity_user_barrier(pool: &PgPool, owner: i32) -> Result<()> {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let waiting: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM pg_stat_activity \
                WHERE datname=current_database() AND wait_event_type='Lock' \
                AND $1=ANY(pg_blocking_pids(pid)) AND query LIKE '%users%' \
                AND query ILIKE '%FOR%UPDATE%')",
            )
            .bind(owner)
            .fetch_one(pool)
            .await?;
            if waiting {
                return Ok::<(), anyhow::Error>(());
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .map_err(|_| anyhow!("membership request did not reach its observed user lock barrier"))?
}

#[tokio::test]
#[ignore = "deterministic authority revocation during user-lock waits inside an owned identity_phase01_* database"]
async fn membership_lifecycle_phase01_authority_rechecked_after_lock_wait() -> Result<()> {
    let database = Database::create(i64::MAX).await?;
    let result = async {
        let mut h = Harness::create(&database.pool).await?;
        for scenario in ["session","permission","organization_status","organization_expiry","tenant_status","tenant_expiry"] {
            let target = user(&h.pool,&format!("identity-wait-{scenario}"),false).await?;
            let existing = if matches!(scenario,"permission" | "organization_expiry" | "tenant_expiry") {
                Some(member(&h.pool,target,h.child,"EMPLOYEE").await?)
            } else { None };
            let (fresh_actor,session_id) = session(&h.pool,h.actor,h.tenant,h.root).await?;
            h.admin = fresh_actor;
            let mut blocker = h.pool.begin().await?;
            let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
                .fetch_one(&mut *blocker).await?;
            sqlx::query("SELECT id FROM users WHERE id=$1 FOR UPDATE")
                .bind(target).execute(&mut *blocker).await?;
            let request_app = h.app.clone();
            let request_token = h.admin.clone();
            let target_org = h.child;
            let request = tokio::spawn(async move {
                if let Some(member) = existing {
                    call(&request_app,&request_token,Method::PUT,&format!("/api/memberships/{member}/status"),
                        json!({"status":"DISABLED","expectedIdentityVersion":1})).await
                } else {
                    call(&request_app,&request_token,Method::POST,"/api/memberships",json!({
                        "userId":target,"organizationId":target_org,"memberType":"EMPLOYEE"
                    })).await
                }
            });
            if let Err(error) = wait_for_identity_user_barrier(&h.pool,pid).await {
                blocker.rollback().await?;
                request.abort();
                let _ = request.await;
                return Err(error);
            }
            match scenario {
                "session" => {
                    sqlx::query("UPDATE platform_sessions SET revoked_at=clock_timestamp() WHERE id=$1")
                        .bind(session_id).execute(&h.pool).await?;
                }
                "permission" => {
                    sqlx::query("DELETE FROM organization_menus WHERE organization_id=$1 AND menu_id IN(SELECT id FROM menus WHERE permission='system:user:write')")
                        .bind(h.root).execute(&h.pool).await?;
                }
                "organization_status" => {
                    sqlx::query("UPDATE organizations SET status='DISABLED' WHERE id=$1")
                        .bind(h.child).execute(&h.pool).await?;
                }
                "organization_expiry" => {
                    // The request transaction already exists. Its fixed now()
                    // predates this expiry; only a current authority clock rejects it.
                    sqlx::query("UPDATE organizations SET expires_at=clock_timestamp() WHERE id=$1")
                        .bind(h.child).execute(&h.pool).await?;
                }
                "tenant_status" => {
                    sqlx::query("UPDATE tenants SET status='DISABLED' WHERE id=$1")
                        .bind(h.tenant).execute(&h.pool).await?;
                }
                "tenant_expiry" => {
                    sqlx::query("UPDATE tenants SET expires_at=clock_timestamp() WHERE id=$1")
                        .bind(h.tenant).execute(&h.pool).await?;
                }
                _ => unreachable!(),
            }
            blocker.rollback().await?;
            let reply = tokio::time::timeout(Duration::from_secs(20),request)
                .await.map_err(|_| anyhow!("authority-revoked membership request did not finish"))???;
            ensure!([StatusCode::UNAUTHORIZED,StatusCode::FORBIDDEN,StatusCode::NOT_FOUND].contains(&reply.status),
                "{scenario} changed during the lock wait but returned {}",reply.status);
            let written: i64 = sqlx::query_scalar("SELECT (SELECT count(*) FROM memberships WHERE user_id=$1)+(SELECT count(*) FROM audit_logs WHERE request_id=$2)")
                .bind(target).bind(reply.request_id).fetch_one(&h.pool).await?;
            ensure!(written == i64::from(existing.is_some()),"{scenario} revocation committed a member or success audit after the wait");
            if let Some(member) = existing {
                let stored: (String,i64) = sqlx::query_as("SELECT status,identity_version FROM memberships WHERE id=$1")
                    .bind(member).fetch_one(&h.pool).await?;
                ensure!(stored == ("ENABLED".into(),1),"{scenario} revocation still committed a status/version mutation");
            }
            sqlx::query("UPDATE organizations SET status='ENABLED',expires_at=NULL WHERE id=$1")
                .bind(h.child).execute(&h.pool).await?;
            sqlx::query("UPDATE tenants SET status='ENABLED',expires_at=NULL WHERE id=$1")
                .bind(h.tenant).execute(&h.pool).await?;
            sqlx::query("INSERT INTO organization_menus(organization_id,menu_id) SELECT $1,id FROM menus WHERE permission='system:user:write' ON CONFLICT DO NOTHING")
                .bind(h.root).execute(&h.pool).await?;
            eprintln!("identity_phase01 authority_after_user_lock_wait={scenario} result=PASS");
        }
        Ok(())
    }.await;
    database.finish(result).await
}
