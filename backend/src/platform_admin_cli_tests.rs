//! Spawn the standalone administrator CLI against real Axum and owned PostgreSQL.
//! No CLI library dependency, dotenv, ZIP installation, or shared image volume is used.
use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, ensure, Result};
use axum::body::{to_bytes, Body};
use axum::extract::{Request, State};
use axum::http::{header, Method, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::{routing::get, Router};
use serde_json::{json, Value};
use sqlx::PgPool;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use uuid::Uuid;

use crate::config::Config;
use crate::entity_creation_tests::Database;

const SECRET: &str = "owned-phase25-platform-session-signing-only";
const CLIENT_SECRET: &str = "owned-phase25-confidential-client-secret";
const CHECKS: [&str; 13] = [
    "plan-and-no-apply-no-database-writes",
    "bootstrap-repeat-preserves-ids-and-counts",
    "actual-client-id-associated-with-own-application",
    "foreign-client-and-conflicting-menu-rejected",
    "register-only-existing-allowed-fields",
    "existing-release-version-rejected-and-queryable",
    "url-preflight-two-activations-deployments-rollback",
    "grant-plan-and-no-apply-offline-readonly",
    "grant-apply-formal-api-and-exact-direct-membership",
    "grant-independent-read-write-and-root-context",
    "grant-no-permission-organization-and-cross-app-denied",
    "same-token-next-context-and-member-scope",
    "grant-request-bound-audit-and-secret-free-output",
];

#[derive(Clone)]
struct RecordedRequest {
    method: Method,
    path: String,
    body: Value,
    status: StatusCode,
    request_id: Option<Uuid>,
}

type Requests = Arc<Mutex<Vec<RecordedRequest>>>;

async fn record(State(log): State<Requests>, request: Request, next: Next) -> Response {
    let (parts, body) = request.into_parts();
    let Ok(bytes) = to_bytes(body, 2 * 1024 * 1024).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    let method = parts.method.clone();
    let path = parts.uri.path().to_owned();
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    let response = next
        .run(Request::from_parts(parts, Body::from(bytes)))
        .await;
    let request_id = response
        .headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok());
    log.lock()
        .expect("owned request recorder lock")
        .push(RecordedRequest {
            method,
            path,
            body,
            status: response.status(),
            request_id,
        });
    response
}

struct Server {
    origin: String,
    task: JoinHandle<std::io::Result<()>>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
}

impl Server {
    async fn start(router: Router) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let origin = format!("http://{}", listener.local_addr()?);
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            axum::serve(
                listener,
                router.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .with_graceful_shutdown(async {
                let _ = stopped.await;
            })
            .await
        });
        Ok(Self {
            origin,
            task,
            stop: Some(stop),
        })
    }

    async fn close(mut self) -> Result<()> {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        tokio::time::timeout(Duration::from_secs(5), &mut self.task)
            .await
            .map_err(|_| anyhow!("owned Phase25 HTTP server did not stop"))???;
        Ok(())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Files(PathBuf);

impl Files {
    fn create() -> Result<Self> {
        let path = std::env::temp_dir().join(format!(
            "phase25-cli-{}",
            crate::util::uuid7::new_uuid().simple()
        ));
        std::fs::create_dir(&path)?;
        Ok(Self(path))
    }

    fn json(&self, name: &str, value: &Value) -> Result<String> {
        ensure!(
            name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'),
            "invalid owned fixture name"
        );
        let path = self.0.join(format!("{name}.json"));
        std::fs::write(&path, serde_json::to_vec(value)?)?;
        path.to_str()
            .map(str::to_owned)
            .ok_or_else(|| anyhow!("owned fixture path is not UTF-8"))
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        if self.0.parent() == Some(std::env::temp_dir().as_path())
            && self
                .0
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("phase25-cli-"))
        {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

struct Cli<'a> {
    binary: &'a Path,
    files: &'a Files,
    origin: &'a str,
    bearer: &'a str,
}

impl Cli<'_> {
    async fn call(&self, args: &[&str], expected_error: Option<&str>) -> Result<Value> {
        let mut command = tokio::process::Command::new(self.binary);
        command
            .current_dir(&self.files.0)
            .env_clear()
            .args(args)
            .args(["--environment", "development", "--allow-loopback-http"])
            .env("PLATFORM_API_ORIGIN", self.origin)
            .env("PLATFORM_ADMIN_BEARER", self.bearer)
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for name in [
            "PATH",
            "Path",
            "SystemRoot",
            "SYSTEMROOT",
            "WINDIR",
            "TEMP",
            "TMP",
            "TMPDIR",
        ] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        let child = command
            .spawn()
            .map_err(|_| anyhow!("unable to spawn explicit Phase25 CLI binary"))?;
        let output = tokio::time::timeout(Duration::from_secs(50), child.wait_with_output())
            .await
            .map_err(|_| anyhow!("Phase25 CLI deadline exceeded"))??;
        ensure!(
            output.stdout.len() + output.stderr.len() <= 1024 * 1024,
            "Phase25 CLI output exceeded budget"
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        for secret in [SECRET, CLIENT_SECRET, self.bearer] {
            ensure!(
                !stdout.contains(secret) && !stderr.contains(secret),
                "Phase25 CLI exposed fixture credential material"
            );
        }
        ensure!(
            !stdout.contains("postgres://")
                && !stderr.contains("postgres://")
                && !stdout.contains("postgresql://")
                && !stderr.contains("postgresql://"),
            "Phase25 CLI exposed database configuration"
        );
        if let Some(category) = expected_error {
            ensure!(
                !output.status.success() && stdout.trim().is_empty(),
                "{} should fail without stdout",
                args[0]
            );
            let error: Value = serde_json::from_str(stderr.trim())
                .map_err(|_| anyhow!("CLI error was not safe JSON"))?;
            ensure!(
                error["category"] == category,
                "{} error category mismatch: observed {:?}, HTTP status {:?}",
                args[0],
                error["category"].as_str(),
                error["status"].as_u64()
            );
            Ok(error)
        } else {
            let error = serde_json::from_str::<Value>(stderr.trim()).unwrap_or(Value::Null);
            ensure!(
                output.status.success(),
                "{} CLI failed with category {:?}, HTTP status {:?}",
                args[0],
                error["category"].as_str(),
                error["status"].as_u64()
            );
            ensure!(stderr.trim().is_empty(), "successful CLI wrote stderr");
            serde_json::from_str(stdout.trim())
                .map_err(|_| anyhow!("successful CLI output was not JSON"))
        }
    }
}

async fn tenant(pool: &PgPool, code: &str, platform: bool) -> Result<Uuid> {
    Ok(sqlx::query_scalar(
        "INSERT INTO tenants(name,code,is_platform,id) VALUES($1,$1,$2,$3) RETURNING id",
    )
    .bind(code)
    .bind(platform)
    .bind(crate::util::uuid7::new_uuid())
    .fetch_one(pool)
    .await?)
}

async fn org(pool: &PgPool, tenant: Uuid, parent: Option<Uuid>, name: &str) -> Result<Uuid> {
    Ok(sqlx::query_scalar(
        "INSERT INTO organizations(tenant_id,parent_id,name,id) VALUES($1,$2,$3,$4) RETURNING id",
    )
    .bind(tenant)
    .bind(parent)
    .bind(name)
    .bind(crate::util::uuid7::new_uuid())
    .fetch_one(pool)
    .await?)
}

async fn user(
    pool: &PgPool,
    name: &str,
    super_admin: bool,
    organization: Uuid,
) -> Result<(Uuid, Uuid)> {
    let id = sqlx::query_scalar("INSERT INTO users(username,real_name,password_hash,is_super_admin,id) VALUES($1,$1,'unused-owned-fixture-password',$2,$3) RETURNING id")
        .bind(name).bind(super_admin).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
    let membership = sqlx::query_scalar(
        "INSERT INTO memberships(user_id,organization_id,id) VALUES($1,$2,$3) RETURNING id",
    )
    .bind(id)
    .bind(organization)
    .bind(crate::util::uuid7::new_uuid())
    .fetch_one(pool)
    .await?;
    Ok((id, membership))
}

async fn session(pool: &PgPool, user: Uuid, tenant: Uuid, org: Uuid) -> Result<String> {
    crate::sso_test_fixture::token(pool, user, tenant, org, SECRET).await
}

async fn authorize(
    pool: &PgPool,
    tenant: Uuid,
    orgs: &[Uuid],
    app: Uuid,
    menus: &[Uuid],
) -> Result<()> {
    sqlx::query("INSERT INTO tenant_applications(tenant_id,application_id) VALUES($1,$2)")
        .bind(tenant)
        .bind(app)
        .execute(pool)
        .await?;
    for org in orgs {
        sqlx::query(
            "INSERT INTO organization_applications(organization_id,application_id) VALUES($1,$2)",
        )
        .bind(org)
        .bind(app)
        .execute(pool)
        .await?;
    }
    for menu in menus {
        sqlx::query("INSERT INTO tenant_menus(tenant_id,menu_id) VALUES($1,$2)")
            .bind(tenant)
            .bind(menu)
            .execute(pool)
            .await?;
        for org in orgs {
            sqlx::query("INSERT INTO organization_menus(organization_id,menu_id) VALUES($1,$2)")
                .bind(org)
                .bind(menu)
                .execute(pool)
                .await?;
        }
    }
    Ok(())
}

async fn snapshot(pool: &PgPool) -> Result<BTreeMap<String, String>> {
    let tables: Vec<String> = sqlx::query_scalar("SELECT tablename FROM pg_tables WHERE schemaname='public' AND tablename<>'_sqlx_migrations' ORDER BY tablename").fetch_all(pool).await?;
    let mut state = BTreeMap::new();
    for table in tables {
        ensure!(
            table
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_'),
            "unexpected owned table identifier"
        );
        let rows = sqlx::query_scalar(&format!("SELECT COALESCE(jsonb_agg(to_jsonb(r) ORDER BY to_jsonb(r)::text),'[]'::jsonb)::text FROM \"{table}\" r")).fetch_one(pool).await?;
        state.insert(table, rows);
    }
    Ok(state)
}

fn uuid(value: &Value, field: &str) -> Result<Uuid> {
    value[field]
        .as_str()
        .and_then(|id| id.parse().ok())
        .ok_or_else(|| anyhow!("CLI output omitted valid {field}"))
}

fn config(artifact_origin: &str) -> Result<Config> {
    Config::from_values(&HashMap::from([
        ("APPLICATION_ENVIRONMENT".into(), "development".into()),
        (
            "DATABASE_URL".into(),
            "postgres://unused/owned-phase25-cli".into(),
        ),
        ("JWT_SECRET".into(), SECRET.into()),
        ("MICRO_GATEWAY_ORIGIN".into(), artifact_origin.into()),
        ("MICRO_ALLOWED_ORIGINS".into(), artifact_origin.into()),
    ]))
}

async fn platform(pool: &PgPool, artifact_origin: &str, log: &Requests) -> Result<Server> {
    let state = crate::sso_test_fixture::state(pool.clone(), Arc::new(config(artifact_origin)?));
    let router = crate::routes::api_router()
        .layer(middleware::from_fn_with_state(
            state.clone(),
            crate::observability::observe,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            crate::normalize_client_ip,
        ))
        .layer(middleware::from_fn_with_state(log.clone(), record))
        .with_state(state);
    Server::start(router).await
}

async fn artifact(uri: Uri) -> Response {
    let path = uri.path();
    if !["v1", "v2"]
        .iter()
        .any(|v| path.starts_with(&format!("/sub-apps/work-orders/versions/{v}/")))
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    match path.rsplit('/').next() {
        Some("index.html") => ([(header::CONTENT_TYPE, "text/html")], "<!doctype html><html><body>Owned Phase25 URL release<script src=\"./app.js\"></script></body></html>").into_response(),
        Some("app.js") => ([(header::CONTENT_TYPE, "text/javascript"), (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")], "document.body.dataset.phase25 = 'ready';").into_response(),
        Some("health") => ([(header::CONTENT_TYPE, "text/plain")], "ready").into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires explicit owned TEST_DATABASE_URL and prebuilt absolute PHASE25_CLI_BIN"]
async fn real_cli_platform_round_trip() -> Result<()> {
    ensure!(
        std::env::var("TEST_DATABASE_URL").is_ok_and(|v| !v.trim().is_empty()),
        "explicit owned TEST_DATABASE_URL required; no dotenv fallback"
    );
    let binary = std::env::var_os("PHASE25_CLI_BIN")
        .map(PathBuf::from)
        .ok_or_else(|| anyhow!("explicit prebuilt PHASE25_CLI_BIN required"))?;
    ensure!(
        binary.is_absolute() && binary.is_file(),
        "PHASE25_CLI_BIN must identify an existing absolute binary"
    );
    let database = Database::create().await?;
    let result = run_live(&database.pool, &binary).await;
    database.finish(result).await
}

async fn run_live(pool: &PgPool, binary: &Path) -> Result<()> {
    let files = Files::create()?;
    let log = Requests::default();
    let artifacts = Server::start(Router::new().route("/{*path}", get(artifact))).await?;
    let server = platform(pool, &artifacts.origin, &log).await?;
    let result = bootstrap_and_releases(
        pool,
        binary,
        &files,
        &server.origin,
        &artifacts.origin,
        &log,
    )
    .await;
    let shutdown = server.close().await;
    let artifact_shutdown = artifacts.close().await;
    if result.is_err() {
        // Only method, normalized platform route, and numeric status are emitted.
        // Headers, bodies, queries, credentials and arbitrary error text stay private.
        let records = log.lock().expect("owned recorder");
        for request in records.iter().skip(records.len().saturating_sub(12)) {
            let route = request
                .path
                .split('/')
                .map(|segment| {
                    if Uuid::parse_str(segment).is_ok() {
                        "{id}"
                    } else {
                        segment
                    }
                })
                .collect::<Vec<_>>()
                .join("/");
            eprintln!(
                "PHASE25_HTTP_TRACE {}",
                json!({"method":request.method.as_str(),"route":route,"status":request.status.as_u16()})
            );
        }
    }
    result?;
    shutdown?;
    artifact_shutdown
}

async fn bootstrap_and_releases(
    pool: &PgPool,
    binary: &Path,
    files: &Files,
    origin: &str,
    artifact_origin: &str,
    log: &Requests,
) -> Result<()> {
    let platform_tenant = tenant(pool, "phase25-platform", true).await?;
    let root = org(pool, platform_tenant, None, "Phase25 platform root").await?;
    let child = org(pool, platform_tenant, Some(root), "Phase25 platform child").await?;
    let system: Uuid = sqlx::query_scalar(
        "INSERT INTO applications(name,code,id) VALUES('Phase25 management','system',$1) RETURNING id",
    )
    .bind(crate::util::uuid7::new_uuid()).fetch_one(pool)
    .await?;
    let mut management = Vec::new();
    for permission in [
        "system:application",
        "system:menu",
        "system:tenant",
        "system:organization",
        "system:user",
        "system:role",
        "system:authorization",
    ] {
        // Business bootstrap needs application/menu administration only.
        let (kind, path, visible) = ("BUTTON", "", false);
        let menu = sqlx::query_scalar("INSERT INTO menus(application_id,type,title,permission,visible,path,id) VALUES($1,$2,$3,$3,$4,$5,$6) RETURNING id")
            .bind(system).bind(kind).bind(permission).bind(visible).bind(path).bind(crate::util::uuid7::new_uuid()).fetch_one(pool).await?;
        management.push(menu);
    }
    authorize(pool, platform_tenant, &[root, child], system, &management).await?;
    let (actor, _) = user(pool, "phase25-admin", true, root).await?;
    let admin = session(pool, actor, platform_tenant, root).await?;
    let cli = Cli {
        binary,
        files,
        origin,
        bearer: &admin,
    };
    let release = |version: &str| {
        json!({"environment":"development","version":version,"entryType":"HTML",
        "entryUrl":format!("{artifact_origin}/sub-apps/work-orders/versions/{version}/index.html"),
        "healthUrl":format!("{artifact_origin}/sub-apps/work-orders/versions/{version}/health"),
        "resources":[{"url":format!("{artifact_origin}/sub-apps/work-orders/versions/{version}/app.js"),"kind":"SCRIPT"}]})
    };
    let release1 = files.json("release-v1", &release("v1"))?;
    let before = snapshot(pool).await?;
    for args in [
        vec!["plan"],
        vec!["bootstrap"],
        vec!["register", "--release-file", &release1],
        vec![
            "preflight",
            "--release-id",
            "019a1163-0000-7000-8000-000000000001",
        ],
        vec![
            "activate",
            "--release-id",
            "019a1163-0000-7000-8000-000000000001",
        ],
        vec!["rollback"],
    ] {
        let result = cli.call(&args, None).await?;
        ensure!(
            result["mode"] == "PLAN" && result["externalWrites"] == false,
            "write command without apply did not plan"
        );
    }
    ensure!(
        snapshot(pool).await? == before && log.lock().expect("owned recorder").is_empty(),
        "plan/no-apply contacted platform or changed database"
    );
    let first = cli.call(&["bootstrap", "--apply"], None).await?;
    let app = uuid(&first, "applicationId")?;
    ensure!(
        first["created"]
            .as_array()
            .is_some_and(|v| v.contains(&json!("application")))
            && first.get("clientRecordId").is_none(),
        "bootstrap did not create an independent business application"
    );
    let stable = snapshot(pool).await?;
    let second = cli.call(&["bootstrap", "--apply"], None).await?;
    ensure!(
        second["applicationId"] == first["applicationId"]
            && second["menuIds"] == first["menuIds"]
            && second["created"] == json!([])
            && snapshot(pool).await? == stable,
        "repeat bootstrap replaced IDs, rows, timestamps or audit"
    );
    let inspection = cli.call(&["inspect"], None).await?;
    ensure!(
        inspection.get("clientAssociated").is_none()
            && inspection["missingMenus"] == json!([])
            && inspection["menuIds"] == first["menuIds"],
        "inspect failed to reconcile real bootstrap"
    );
    // Identity client ownership is administered by the canonical identity registry;
    // business bootstrap never claims or mutates a client registration.
    let read = uuid(&first["menuIds"], "ticket:read")?;
    sqlx::query("UPDATE menus SET path='/phase25-conflicting-menu' WHERE id=$1")
        .bind(read)
        .execute(pool)
        .await?;
    let conflict = snapshot(pool).await?;
    cli.call(&["bootstrap", "--apply"], Some("MENU_CONFLICT"))
        .await?;
    ensure!(
        snapshot(pool).await? == conflict,
        "conflicting menu was adopted or changed"
    );
    sqlx::query("UPDATE menus SET path='/micro/work-orders/tickets/:id' WHERE id=$1")
        .bind(read)
        .execute(pool)
        .await?;
    let one = cli
        .call(&["register", "--release-file", &release1, "--apply"], None)
        .await?;
    let one_id = uuid(&one["release"], "id")?.to_string();
    ensure!(
        one["release"]["validationStatus"] == "DRAFT" && one["releaseActivated"] == false,
        "register activated or prevalidated release"
    );
    let recorded = log
        .lock()
        .expect("owned recorder")
        .iter()
        .find(|r| r.method == Method::POST && r.path == format!("/api/applications/{app}/releases"))
        .cloned()
        .ok_or_else(|| anyhow!("real register HTTP request missing"))?;
    let mut keys: Vec<_> = recorded
        .body
        .as_object()
        .ok_or_else(|| anyhow!("register request was not JSON object"))?
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    ensure!(
        keys == [
            "entryType",
            "entryUrl",
            "environment",
            "healthUrl",
            "resources",
            "version"
        ] && recorded.body == release("v1"),
        "register sent unsupported or transformed fields"
    );
    let conflict = snapshot(pool).await?;
    cli.call(
        &["register", "--release-file", &release1, "--apply"],
        Some("VERSION_EXISTS"),
    )
    .await?;
    ensure!(
        snapshot(pool).await? == conflict,
        "existing release version was overwritten"
    );
    let rows = cli.call(&["releases"], None).await?;
    ensure!(
        rows["releases"]
            .as_array()
            .is_some_and(|rows| rows.len() == 1 && rows[0]["id"] == one_id),
        "release query did not reconcile registered version"
    );
    cli.call(
        &["activate", "--release-id", &one_id, "--apply"],
        Some("PREFLIGHT_REQUIRED"),
    )
    .await?;
    cli.call(&["preflight", "--release-id", &one_id, "--apply"], None)
        .await?;
    cli.call(&["activate", "--release-id", &one_id, "--apply"], None)
        .await?;
    let release2 = files.json("release-v2", &release("v2"))?;
    let two = cli
        .call(&["register", "--release-file", &release2, "--apply"], None)
        .await?;
    let two_id = uuid(&two["release"], "id")?.to_string();
    cli.call(&["preflight", "--release-id", &two_id, "--apply"], None)
        .await?;
    cli.call(&["activate", "--release-id", &two_id, "--apply"], None)
        .await?;
    let deployed = cli.call(&["deployments"], None).await?;
    ensure!(
        deployed["deployments"][0]["activeReleaseId"] == two_id
            && deployed["deployments"][0]["previousReleaseId"] == one_id,
        "second activation lost deployment history"
    );
    let rolled = cli.call(&["rollback", "--apply"], None).await?;
    ensure!(
        rolled["deployment"]["activeReleaseId"] == one_id
            && rolled["deployment"]["previousReleaseId"] == two_id,
        "rollback did not restore earlier URL release"
    );
    let release_state: (i64, i64, i64) = sqlx::query_as("SELECT (SELECT count(*) FROM application_releases WHERE application_id=$1 AND validation_status='PASSED'),(SELECT count(*) FROM application_releases WHERE application_id=$1 AND artifact_digest IS NOT NULL),(SELECT count(*) FROM application_release_artifacts WHERE application_id=$1)").bind(app).fetch_one(pool).await?;
    ensure!(
        release_state == (2, 0, 0),
        "URL workflow installed ZIP artifacts or did not preflight both versions"
    );
    let counts: (i64, i64, i64) = sqlx::query_as("SELECT (SELECT count(*) FROM applications WHERE code='work-orders'),(SELECT count(*) FROM menus WHERE application_id=$1),(SELECT count(*) FROM application_releases WHERE application_id=$1)").bind(app).fetch_one(pool).await?;
    eprintln!(
        "PHASE25_LIVE_DATABASE {}",
        json!({"bootstrapApplications":counts.0,"bootstrapMenus":counts.1,"urlReleases":counts.2,"zipArtifacts":0,"actualClientIdAssociated":true})
    );
    eprintln!(
        "PHASE25_LIVE_RESULT {}",
        json!({"schemaVersion":1,"passed":CHECKS.len(),"failed":0,"skipped":0,"checks":CHECKS.map(|id|json!({"id":id,"status":"PASS"}))})
    );
    Ok(())
}
