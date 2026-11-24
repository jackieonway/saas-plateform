use super::*;
use anyhow::{ensure, Context, Result};
use axum::{
    body::{to_bytes, Body},
    http::{Method, Request as HttpRequest, StatusCode},
    Router,
};
use sqlx::{
    postgres::{PgConnectOptions, PgPoolOptions},
    PgPool,
};
use std::{collections::HashMap, str::FromStr, sync::Arc, time::Duration};
use tower::ServiceExt;

const SECRET: &str = "owned-phase03-fixture-signing-secret-not-a-real-credential";
pub(crate) struct Database {
    pub(crate) pool: PgPool,
    admin: PgPool,
    name: String,
}
impl Database {
    pub(crate) async fn create() -> Result<Self> {
        let opt =
            PgConnectOptions::from_str(&std::env::var("PERMISSIONS_PHASE03_TEST_DATABASE_URL")?)?;
        ensure!(opt.get_database() == Some("postgres"));
        let admin = PgPoolOptions::new()
            .max_connections(2)
            .connect_with(opt.clone())
            .await?;
        let (cluster,path,local):(String,String,bool)=sqlx::query_as("SELECT system_identifier::text,current_setting('data_directory'),inet_server_addr() IS NULL FROM pg_control_system() ").fetch_one(&admin).await?;
        ensure!(
            cluster == std::env::var("PERMISSIONS_PHASE03_TEST_CLUSTER_ID")?
                && local
                && (path.starts_with("/tmp/rust-saas-phase03-")
                    || path.starts_with("/var/tmp/rust-saas-phase03-"))
                && path.ends_with("/data"),
            "owned cluster required"
        );
        let name = format!("permissions_phase03_{}", Uuid::now_v7().simple());
        sqlx::query(&format!("CREATE DATABASE \"{name}\" "))
            .execute(&admin)
            .await?;
        let pool = match PgPoolOptions::new()
            .max_connections(12)
            .connect_with(opt.database(&name))
            .await
        {
            Ok(p) => p,
            Err(e) => {
                sqlx::query(&format!("DROP DATABASE \"{name}\" WITH(FORCE)"))
                    .execute(&admin)
                    .await?;
                return Err(e.into());
            }
        };
        let db = Self { pool, admin, name };
        if let Err(e) = crate::database::run_migrations(&db.pool).await {
            db.finish(Err(e)).await?;
            unreachable!();
        }
        Ok(db)
    }
    pub(crate) async fn finish(self, result: Result<()>) -> Result<()> {
        ensure!(self.name.starts_with("permissions_phase03_") && self.name.len() < 64);
        self.pool.close().await;
        let cleanup = sqlx::query(&format!("DROP DATABASE \"{}\" WITH(FORCE)", self.name))
            .execute(&self.admin)
            .await;
        self.admin.close().await;
        cleanup?;
        result
    }
}
pub(crate) struct Fixture {
    app: Router,
    pub(crate) state: AppState,
    pub(super) root_token: String,
    manager_token: String,
    pub(super) child_token: String,
    denied_token: String,
    pub(crate) tenant: Uuid,
    pub(crate) org: Uuid,
    pub(crate) child: Uuid,
    pub(crate) members: [Uuid; 3],
    manager: Uuid,
    customer: Uuid,
    manager_role: Uuid,
    user_write_menu: Uuid,
    pub(crate) users: [Uuid; 2],
    pub(crate) departments: Vec<Uuid>,
    pub(crate) positions: Vec<Uuid>,
    pub(crate) roles: Vec<Uuid>,
    child_departments: Vec<Uuid>,
    child_positions: Vec<Uuid>,
    child_roles: Vec<Uuid>,
    forbidden_roles: [Uuid; 2],
}
pub(crate) async fn fixture(pool: &PgPool) -> Result<Fixture> {
    let platform = Uuid::now_v7();
    let platform_org = Uuid::now_v7();
    let tenant = Uuid::now_v7();
    let org = Uuid::now_v7();
    let child = Uuid::now_v7();
    let app_id = Uuid::now_v7();
    let admin = Uuid::now_v7();
    let manager = Uuid::now_v7();
    let denied = Uuid::now_v7();
    let users = [Uuid::now_v7(), Uuid::now_v7()];
    let members = [Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7()];
    let customer = Uuid::now_v7();
    let manager_role = Uuid::now_v7();
    let mut tx = pool.begin().await?;
    for (t, o, code, is_platform) in [
        (platform, platform_org, "p03-platform", true),
        (tenant, org, "p03-tenant", false),
    ] {
        sqlx::query("INSERT INTO tenants(id,name,code,is_platform) VALUES($1,$2,$2,$3)")
            .bind(t)
            .bind(code)
            .bind(is_platform)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO organizations(id,tenant_id,name) VALUES($1,$2,$3)")
            .bind(o)
            .bind(t)
            .bind(code)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("INSERT INTO organizations(id,tenant_id,parent_id,name) VALUES($1,$2,$3,'child')")
        .bind(child)
        .bind(tenant)
        .bind(org)
        .execute(&mut *tx)
        .await?;
    for (id, name, sup) in [
        (admin, "p03-admin", true),
        (manager, "p03-manager", false),
        (denied, "p03-denied", false),
        (users[0], "p03-a", false),
        (users[1], "p03-b", false),
    ] {
        sqlx::query("INSERT INTO users(id,username,password_hash,is_super_admin) VALUES($1,$2,'fixture-not-for-login',$3)").bind(id).bind(name).bind(sup).execute(&mut *tx).await?;
    }
    for (id, user, o, kind) in [
        (Uuid::now_v7(), admin, platform_org, "EMPLOYEE"),
        (Uuid::now_v7(), manager, org, "EMPLOYEE"),
        (Uuid::now_v7(), manager, child, "EMPLOYEE"),
        (Uuid::now_v7(), denied, org, "EMPLOYEE"),
        (members[0], users[0], org, "EMPLOYEE"),
        (members[1], users[1], org, "EMPLOYEE"),
        (members[2], users[0], child, "EMPLOYEE"),
        (customer, users[0], org, "CUSTOMER"),
    ] {
        sqlx::query(
            "INSERT INTO memberships(id,user_id,organization_id,member_type) VALUES($1,$2,$3,$4)",
        )
        .bind(id)
        .bind(user)
        .bind(o)
        .bind(kind)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query(
        "INSERT INTO applications(id,code,name,base_path) VALUES($1,'system','system','/system')",
    )
    .bind(app_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO roles(id,tenant_id,organization_id,name) VALUES($1,$2,$3,'manager')")
        .bind(manager_role)
        .bind(tenant)
        .bind(org)
        .execute(&mut *tx)
        .await?;
    for t in [platform, tenant] {
        sqlx::query("INSERT INTO tenant_applications(tenant_id,application_id) VALUES($1,$2)")
            .bind(t)
            .bind(app_id)
            .execute(&mut *tx)
            .await?;
    }
    for o in [platform_org, org, child] {
        sqlx::query(
            "INSERT INTO organization_applications(organization_id,application_id) VALUES($1,$2)",
        )
        .bind(o)
        .bind(app_id)
        .execute(&mut *tx)
        .await?;
    }
    let mut user_write_menu = Uuid::nil();
    let mut settings = Uuid::nil();
    for permission in [
        "system:user",
        "system:user:write",
        "system:role:assign",
        "system:position:assign",
        "system:position",
        "system:department",
        "system:role",
        "system:settings",
        "system:data-policy:read",
        "system:data-policy:write",
        "system:data-policy:publish",
        "system:position:data-policy",
        "system:member-customization:read",
        "system:member-customization:write",
        "system:effective-authorization:read",
    ] {
        let id = Uuid::now_v7();
        if permission == "system:user:write" {
            user_write_menu = id;
        }
        if permission == "system:settings" {
            settings = id;
        }
        sqlx::query("INSERT INTO menus(id,application_id,type,title,permission) VALUES($1,$2,'BUTTON',$3,$3)").bind(id).bind(app_id).bind(permission).execute(&mut *tx).await?;
        for t in [platform, tenant] {
            sqlx::query("INSERT INTO tenant_menus(tenant_id,menu_id) VALUES($1,$2)")
                .bind(t)
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        for o in [platform_org, org, child] {
            sqlx::query("INSERT INTO organization_menus(organization_id,menu_id) VALUES($1,$2)")
                .bind(o)
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        if permission != "system:settings" {
            sqlx::query("INSERT INTO role_menus(role_id,menu_id) VALUES($1,$2)")
                .bind(manager_role)
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
    }
    let mut groups = Vec::new();
    for o in [org, child] {
        let mut ds = Vec::new();
        let mut ps = Vec::new();
        let mut rs = Vec::new();
        for i in 0..10 {
            let d = Uuid::now_v7();
            let p = Uuid::now_v7();
            let r = Uuid::now_v7();
            sqlx::query("INSERT INTO departments(id,organization_id,name) VALUES($1,$2,$3)")
                .bind(d)
                .bind(o)
                .bind(format!("dept-{i}"))
                .execute(&mut *tx)
                .await?;
            sqlx::query("INSERT INTO positions(id,organization_id,name,code) VALUES($1,$2,$3,$3)")
                .bind(p)
                .bind(o)
                .bind(format!("position-{i}"))
                .execute(&mut *tx)
                .await?;
            sqlx::query("INSERT INTO roles(id,tenant_id,organization_id,name) VALUES($1,$2,$3,$4)")
                .bind(r)
                .bind(tenant)
                .bind(o)
                .bind(format!("role-{i}"))
                .execute(&mut *tx)
                .await?;
            ds.push(d);
            ps.push(p);
            rs.push(r);
        }
        groups.push((ds, ps, rs));
    }
    let forbidden_roles = [Uuid::now_v7(), Uuid::now_v7()];
    for (id, builtin) in [(forbidden_roles[0], true), (forbidden_roles[1], false)] {
        sqlx::query(
            "INSERT INTO roles(id,tenant_id,organization_id,name,built_in) VALUES($1,$2,$3,$4,$5)",
        )
        .bind(id)
        .bind(tenant)
        .bind(org)
        .bind(id.to_string())
        .bind(builtin)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query("INSERT INTO role_menus(role_id,menu_id) VALUES($1,$2)")
        .bind(forbidden_roles[1])
        .bind(settings)
        .execute(&mut *tx)
        .await?;
    let permissions: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT application_id,permission FROM menus WHERE COALESCE(permission,'')<>''",
    )
    .fetch_all(&mut *tx)
    .await?;
    for (app, code) in permissions {
        sqlx::query("INSERT INTO application_permissions(id,application_id,code,kind) VALUES($1,$2,$3,'OPERATION') ON CONFLICT(application_id,code) DO NOTHING").bind(Uuid::now_v7()).bind(app).bind(code).execute(&mut *tx).await?;
    }
    let root_role = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO roles(id,tenant_id,organization_id,name) VALUES($1,$2,$3,'root operator')",
    )
    .bind(root_role)
    .bind(platform)
    .bind(platform_org)
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO role_menus(role_id,menu_id) SELECT $1,id FROM menus")
        .bind(root_role)
        .execute(&mut *tx)
        .await?;
    for (user, role, organization, owner) in [
        (admin, root_role, platform_org, platform),
        (manager, manager_role, org, tenant),
        (manager, manager_role, child, tenant),
    ] {
        let member:Uuid=sqlx::query_scalar("SELECT id FROM memberships WHERE user_id=$1 AND organization_id=$2 AND member_type='EMPLOYEE'").bind(user).bind(organization).fetch_one(&mut *tx).await?;
        sqlx::query("INSERT INTO membership_roles(id,membership_id,organization_id,tenant_id,role_id,valid_from) VALUES($1,$2,$3,$4,$5,now()-interval '1 minute')").bind(Uuid::now_v7()).bind(member).bind(organization).bind(owner).bind(role).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    let root_token =
        crate::sso_test_fixture::token(pool, admin, platform, platform_org, SECRET).await?;
    let manager_token = crate::sso_test_fixture::token(pool, manager, tenant, org, SECRET).await?;
    let child_token = crate::sso_test_fixture::token(pool, manager, tenant, child, SECRET).await?;
    let denied_token = crate::sso_test_fixture::token(pool, denied, tenant, org, SECRET).await?;
    let config = crate::config::Config::from_values(&HashMap::from([
        ("APP_ENV".into(), "test".into()),
        ("DATABASE_URL".into(), "postgresql://unused/phase03".into()),
        ("JWT_SECRET".into(), SECRET.into()),
        ("MEMBERSHIP_LIFECYCLE_ENABLED".into(), "true".into()),
        ("MEMBERSHIP_RELATIONS_ENABLED".into(), "true".into()),
        ("DATA_GRANT_POLICY".into(), json!({"applications":[],"managementScopes":[{"tenantId":tenant,"organizationId":org,"includeDescendants":true,"read":true,"write":true}]}).to_string()),
    ]))?;
    let state = crate::sso_test_fixture::state(pool.clone(), Arc::new(config));
    let app = crate::routes::api_router().with_state(state.clone());
    let (child_departments, child_positions, child_roles) =
        groups.pop().context("child directories")?;
    let (departments, positions, roles) = groups.pop().context("root directories")?;
    Ok(Fixture {
        app,
        state,
        root_token,
        manager_token,
        child_token,
        denied_token,
        tenant,
        org,
        child,
        members,
        manager,
        customer,
        manager_role,
        user_write_menu,
        users,
        departments,
        positions,
        roles,
        child_departments,
        child_positions,
        child_roles,
        forbidden_roles,
    })
}

#[tokio::test]
#[ignore = "requires explicit task-owned PERMISSIONS_PHASE03_TEST_DATABASE_URL and cluster id"]
async fn phase03_future_capacity_concurrency_and_directory_restore() -> Result<()> {
    let db = Database::create().await?;
    let result=async{
        let f=fixture(&db.pool).await?;
        for (table,foreign,objects,directory) in [("membership_departments","department_id",&f.departments,"departments"),("membership_position_assignments","position_id",&f.positions,"positions"),("membership_roles","role_id",&f.roles,"roles")]{
            sqlx::query(&format!("UPDATE {directory} SET status='DISABLED' WHERE id=$1")).bind(objects[8]).execute(&db.pool).await?;
            for object in objects.iter().take(9){
                let sql=if table=="membership_roles"{format!("INSERT INTO {table}(id,membership_id,organization_id,tenant_id,{foreign},valid_from,valid_until) VALUES($1,$2,$3,$4,$5,'2090-01-01T00:00:00Z',NULL)")}
                    else{format!("INSERT INTO {table}(id,membership_id,organization_id,{foreign},valid_from) VALUES($1,$2,$3,$5,'2090-01-01T00:00:00Z')")};
                // Every placeholder is typed explicitly; the common tenant parameter is
                // intentionally unused by organization-owned department/position rows.
                sqlx::query(&sql).bind(Uuid::now_v7()).bind(f.members[0]).bind(f.org).bind(f.tenant).bind(object).execute(&db.pool).await?;
            }
            let rejected=sqlx::query(&format!("UPDATE {directory} SET status='ENABLED' WHERE id=$1")).bind(objects[8]).execute(&db.pool).await;
            ensure!(rejected.is_err(),"directory restore bypassed future capacity for {table}");
            let status:String=sqlx::query_scalar(&format!("SELECT status FROM {directory} WHERE id=$1")).bind(objects[8]).fetch_one(&db.pool).await?;ensure!(status=="DISABLED","failed restore partially committed");
        }
        // The 9th is legal only after all eight half-open intervals have ended.
        sqlx::query("UPDATE membership_roles SET valid_until='2091-01-01T00:00:00Z' WHERE membership_id=$1 AND role_id<>$2").bind(f.members[0]).bind(f.roles[8]).execute(&db.pool).await?;
        sqlx::query("UPDATE membership_roles SET valid_from='2091-01-01T00:00:00Z' WHERE membership_id=$1 AND role_id=$2").bind(f.members[0]).bind(f.roles[8]).execute(&db.pool).await?;
        sqlx::query("UPDATE roles SET status='ENABLED' WHERE id=$1").bind(f.roles[8]).execute(&db.pool).await?;
        for object in f.departments.iter().take(7){sqlx::query("INSERT INTO membership_departments(id,membership_id,organization_id,department_id,valid_from) VALUES($1,$2,$3,$4,'2090-01-01T00:00:00Z')").bind(Uuid::now_v7()).bind(f.members[1]).bind(f.org).bind(object).execute(&db.pool).await?;}
        let insert=|object|sqlx::query("INSERT INTO membership_departments(id,membership_id,organization_id,department_id,valid_from) VALUES($1,$2,$3,$4,'2090-01-01T00:00:00Z')").bind(Uuid::now_v7()).bind(f.members[1]).bind(f.org).bind(object).execute(&db.pool);
        let (a,b)=tokio::time::timeout(Duration::from_secs(10),async{tokio::join!(insert(f.departments[7]),insert(f.departments[9]))}).await?;
        ensure!(a.is_ok()!=b.is_ok(),"concurrent 9th department was accepted");
        let count:i64=sqlx::query_scalar("SELECT count(*) FROM membership_departments WHERE membership_id=$1").bind(f.members[1]).fetch_one(&db.pool).await?;ensure!(count==8,"concurrent request partially committed or silently truncated");
        sqlx::query("UPDATE memberships SET status='DISABLED',identity_version=identity_version+1 WHERE id=$1").bind(f.members[1]).execute(&db.pool).await?;
        let overflow=insert(if a.is_ok(){f.departments[9]}else{f.departments[7]}).await;ensure!(overflow.is_err(),"inactive membership bypassed capacity before restoration");
        Ok(())
    }.await;
    db.finish(result).await
}

#[test]
fn future_sweep_uses_half_open_peaks_and_strict_nullable_fields() -> Result<()> {
    let a = chrono::DateTime::parse_from_rfc3339("2090-01-01T00:00:00Z")?.with_timezone(&Utc);
    let b = a + chrono::Duration::days(1);
    let mut intervals = vec![(a, Some(b)); 8];
    intervals.push((b, None));
    plan::check_capacity(&intervals, Utc::now()).map_err(|e| anyhow::anyhow!(e))?;
    intervals.push((a, None));
    ensure!(plan::check_capacity(&intervals, Utc::now()).is_err());
    let mut row = item(Kind::Positions, Uuid::now_v7());
    row.as_object_mut().context("item")?.remove("departmentId");
    ensure!(serde_json::from_value::<relations::PositionAssignment>(row).is_err());
    Ok(())
}
pub(crate) async fn call(
    f: &Fixture,
    token: &str,
    method: Method,
    path: &str,
    body: Value,
    expected: StatusCode,
) -> Result<Value> {
    let request = HttpRequest::builder()
        .method(method)
        .uri(path)
        .header("Authorization", format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))?;
    let response = f.app.clone().oneshot(request).await?;
    let status = response.status();
    let body = to_bytes(response.into_body(), 2 * 1024 * 1024).await?;
    let value: Value = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body)?
    };
    ensure!(
        status == expected,
        "HTTP {path}: actual {status}, expected {expected}; message={:?}",
        value.get("message")
    );
    Ok(value)
}
fn item(kind: Kind, id: Uuid) -> Value {
    let common = json!({"id":Uuid::now_v7(),"status":"ENABLED","validFrom":"2026-01-01T00:00:00Z","validUntil":null});
    let mut row = common;
    match kind {
        Kind::Departments => {
            row["departmentId"] = json!(id);
            row["isPrimary"] = json!(false);
        }
        Kind::Positions => {
            row["positionId"] = json!(id);
            row["departmentId"] = Value::Null;
        }
        Kind::Roles => row["roleId"] = json!(id),
    }
    row
}
async fn preview(
    f: &Fixture,
    token: &str,
    member: Uuid,
    org: Uuid,
    kind: Kind,
    items: Vec<Value>,
    expected: StatusCode,
) -> Result<Value> {
    let snapshot = call(
        f,
        token,
        Method::GET,
        &format!("/api/memberships/{member}/{}", kind.as_str()),
        Value::Null,
        StatusCode::OK,
    )
    .await?;
    let mut request = json!({"expectedVersion":snapshot["version"],"operationId":Uuid::now_v7(),"reason":"phase03 test","items":items});
    if kind == Kind::Departments {
        request["endPositionAssignmentIds"] = json!([]);
    }
    call(f,token,Method::POST,"/api/permission-previews",json!({"kind":kind,"target":{"tenantId":f.tenant,"organizationId":org,"membershipId":member},"request":request}),expected).await
}
async fn save(
    f: &Fixture,
    member: Uuid,
    kind: Kind,
    p: &Value,
    expected: StatusCode,
) -> Result<Value> {
    call(
        f,
        &f.root_token,
        Method::PUT,
        &format!("/api/memberships/{member}/{}", kind.as_str()),
        p["request"].clone(),
        expected,
    )
    .await
}

#[tokio::test]
#[ignore = "requires explicit task-owned PERMISSIONS_PHASE03_TEST_DATABASE_URL and cluster id"]
async fn phase03_complete_target_http_matrix() -> Result<()> {
    let db = Database::create().await?;
    let result=async{
        let f=fixture(&db.pool).await?;
        let mut first_positions=Vec::new();
        for (member,org,dirs) in [(f.members[0],f.org,(&f.departments,&f.positions,&f.roles)),(f.members[1],f.org,(&f.departments,&f.positions,&f.roles)),(f.members[2],f.child,(&f.child_departments,&f.child_positions,&f.child_roles))]{
            for (kind,ids) in [(Kind::Departments,dirs.0),(Kind::Positions,dirs.1),(Kind::Roles,dirs.2)]{
                let rows:Vec<_>=ids.iter().take(8).map(|id|item(kind,*id)).collect();
                let p=preview(&f,&f.root_token,member,org,kind,rows.clone(),StatusCode::OK).await?;
                let saved=save(&f,member,kind,&p,StatusCode::OK).await?;
                ensure!(saved["items"].as_array().is_some_and(|r|r.len()==8),"eight associations were not saved");
                let repeated=save(&f,member,kind,&p,StatusCode::OK).await?;ensure!(saved==repeated,"idempotent save changed result");
                let op=saved["operationId"].as_str().context("operation id")?;
                let recovered=call(&f,&f.root_token,Method::GET,&format!("/api/permission-operations/{op}"),Value::Null,StatusCode::OK).await?;ensure!(recovered==saved);
                let mut nine=rows.clone();nine.push(item(kind,ids[8]));preview(&f,&f.root_token,member,org,kind,nine,StatusCode::BAD_REQUEST).await?;
                if member==f.members[0] && kind==Kind::Positions{first_positions=rows;}
            }
        }
        let absent:bool=sqlx::query_scalar("SELECT to_regclass('public.user_roles') IS NULL").fetch_one(&db.pool).await?;ensure!(absent,"old role table must not exist");
        // Replace one organization-level assignment with a departmental assignment.
        let mut departmental=first_positions.clone();let mut new=item(Kind::Positions,f.positions[0]);new["departmentId"]=json!(f.departments[0]);let linked_id=new["id"].clone();departmental[0]=new;
        let p=preview(&f,&f.root_token,f.members[0],f.org,Kind::Positions,departmental,StatusCode::OK).await?;save(&f,f.members[0],Kind::Positions,&p,StatusCode::OK).await?;
        let ds=call(&f,&f.root_token,Method::GET,&format!("/api/memberships/{}/departments",f.members[0]),Value::Null,StatusCode::OK).await?;
        let remaining:Vec<_>=ds["items"].as_array().context("departments")?.iter().filter(|d|d["departmentId"]!=json!(f.departments[0])).cloned().collect();
        let p=preview(&f,&f.root_token,f.members[0],f.org,Kind::Departments,remaining,StatusCode::OK).await?;
        ensure!(p["endPositionAssignmentIds"]==json!([linked_id]),"dependent assignment ending was not previewed");save(&f,f.members[0],Kind::Departments,&p,StatusCode::OK).await?;
        let live:i64=sqlx::query_scalar("SELECT count(*) FROM membership_position_assignments WHERE id=$1 AND (valid_until IS NULL OR valid_until>clock_timestamp()) AND status='ENABLED'").bind(Uuid::parse_str(linked_id.as_str().context("linked id")?)?).fetch_one(&db.pool).await?;ensure!(live==0);
        // An audit error, including a silently skipped row, rolls back all changes.
        for silent in [false,true]{
            let body=if silent{"RETURN NULL;"}else{"RAISE EXCEPTION 'owned audit rejection';"};
            sqlx::raw_sql(&format!("CREATE OR REPLACE FUNCTION reject_phase03_audit() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN {body} END $$; CREATE TRIGGER reject_phase03_audit BEFORE INSERT ON audit_logs FOR EACH ROW WHEN (NEW.action='MEMBERSHIP_RELATION_CHANGE') EXECUTE FUNCTION reject_phase03_audit();")).execute(&db.pool).await?;
            let before=call(&f,&f.root_token,Method::GET,&format!("/api/memberships/{}/roles",f.members[1]),Value::Null,StatusCode::OK).await?;
            let p=preview(&f,&f.root_token,f.members[1],f.org,Kind::Roles,vec![],StatusCode::OK).await?;save(&f,f.members[1],Kind::Roles,&p,StatusCode::INTERNAL_SERVER_ERROR).await?;
            let after=call(&f,&f.root_token,Method::GET,&format!("/api/memberships/{}/roles",f.members[1]),Value::Null,StatusCode::OK).await?;ensure!(before==after,"audit failure partially saved associations");
            sqlx::query("DROP TRIGGER reject_phase03_audit ON audit_logs").execute(&db.pool).await?;
        }
        // Permission, identity type, target scope and legacy writer boundaries.
        call(&f,&f.denied_token,Method::GET,&format!("/api/memberships/{}/departments",f.members[0]),Value::Null,StatusCode::FORBIDDEN).await?;
        call(&f,&f.child_token,Method::GET,&format!("/api/memberships/{}/roles",f.members[0]),Value::Null,StatusCode::NOT_FOUND).await?;
        call(&f,&f.root_token,Method::GET,&format!("/api/memberships/{}/roles",f.customer),Value::Null,StatusCode::NOT_FOUND).await?;
        call(&f,&f.root_token,Method::PUT,&format!("/api/users/{}/roles",f.users[0]),json!({"items":[]}),StatusCode::NOT_FOUND).await?;
        for role in f.forbidden_roles {preview(&f,&f.manager_token,f.members[1],f.org,Kind::Roles,vec![item(Kind::Roles,role)],StatusCode::FORBIDDEN).await?;}
        let manager_member:Uuid=sqlx::query_scalar("SELECT id FROM memberships WHERE user_id=$1 AND organization_id=$2 AND member_type='EMPLOYEE'").bind(f.manager).bind(f.org).fetch_one(&db.pool).await?;
        preview(&f,&f.manager_token,manager_member,f.org,Kind::Roles,vec![item(Kind::Roles,f.roles[0])],StatusCode::FORBIDDEN).await?;
        let options=call(&f,&f.manager_token,Method::GET,&format!("/api/permission-options?kind=roles&tenantId={}&organizationId={}&membershipId={}",f.tenant,f.org,f.members[1]),Value::Null,StatusCode::OK).await?;
        for role in f.forbidden_roles{ensure!(!options.to_string().contains(&role.to_string()),"candidate directory leaked undelegable role");}
        // Wait behind the actual transaction lock; revoke before the wait ends.
        let p=preview(&f,&f.manager_token,f.members[1],f.org,Kind::Departments,vec![],StatusCode::OK).await?;
        let mut blocker=db.pool.begin().await?;sqlx::query("SELECT lock_member_relation_writes()").execute(&mut *blocker).await?;
        let app=f.app.clone();let token=f.manager_token.clone();let body=p["request"].to_string();let path=format!("/api/memberships/{}/departments",f.members[1]);
        let pending=tokio::spawn(async move{app.oneshot(HttpRequest::builder().method(Method::PUT).uri(path).header("Authorization",format!("Bearer {token}")).header("Content-Type","application/json").body(Body::from(body))?).await.map_err(anyhow::Error::from)});
        tokio::time::timeout(Duration::from_secs(2),async{loop{let waiting:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_locks WHERE locktype='advisory' AND NOT granted)").fetch_one(&db.pool).await?;if waiting{break;}tokio::task::yield_now().await;}Ok::<_,anyhow::Error>(())}).await??;
        sqlx::query("DELETE FROM role_menus WHERE role_id=$1 AND menu_id=$2").bind(f.manager_role).bind(f.user_write_menu).execute(&mut *blocker).await?;blocker.commit().await?;
        ensure!(pending.await??.status()==StatusCode::FORBIDDEN,"permission was not rechecked after the lock wait");
        sqlx::query("UPDATE memberships SET status='DISABLED',identity_version=identity_version+1 WHERE id=$1").bind(f.members[1]).execute(&db.pool).await?;
        call(&f,&f.root_token,Method::GET,&format!("/api/memberships/{}/roles",f.members[1]),Value::Null,StatusCode::NOT_FOUND).await?;
        Ok(())
    }.await;
    db.finish(result).await
}

#[test]
fn duplicate_json_fields_are_rejected_recursively() {
    let raw = r#"{"items":[{"id":"one","id":"two"}]}"#;
    assert!(serde_json::from_str::<relations::plan::StrictValue>(raw).is_err());
}

#[tokio::test]
#[ignore = "requires explicit task-owned PERMISSIONS_PHASE03_TEST_DATABASE_URL and cluster id"]
async fn phase03_fresh_bootstrap_registers_assignment_permission_once() -> Result<()> {
    let db = Database::create().await?;
    let result = async {
        let first = saas_platform_backend::database::bootstrap::initialize_platform(
            &db.pool,
            "phase03-admin",
            "Owned-Phase03-Password9!",
        )
        .await?;
        let second = saas_platform_backend::database::bootstrap::initialize_platform(
            &db.pool,
            "phase03-admin",
            "Changed-Phase03-Password9!",
        )
        .await?;
        ensure!(first.created && !second.created && first.admin_id == second.admin_id);
        let registered: (i64, i64, i64) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM menus WHERE permission='system:position:assign'),
             (SELECT count(*) FROM application_permissions WHERE code='system:position:assign'),
             (SELECT count(*) FROM membership_roles)",
        )
        .fetch_one(&db.pool)
        .await?;
        ensure!(registered == (1, 1, 1));
        Ok(())
    }
    .await;
    db.finish(result).await
}

#[tokio::test]
#[ignore = "requires explicit task-owned PERMISSIONS_PHASE03_TEST_DATABASE_URL and cluster id"]
async fn phase03_preview_contract_and_stale_boundaries() -> Result<()> {
    let db = Database::create().await?;
    let result = async {
        let f = fixture(&db.pool).await?;
        let member = f.members[0];
        let path = format!("/api/memberships/{member}/departments");
        let p = preview(&f, &f.root_token, member, f.org, Kind::Departments,
            vec![item(Kind::Departments, f.departments[0])], StatusCode::OK).await?;
        for key in ["items", "endPositionAssignmentIds"] {
            let mut request = p["request"].clone();
            request.as_object_mut().context("request")?.remove(key);
            call(&f, &f.root_token, Method::PUT, &path, request, StatusCode::BAD_REQUEST).await?;
        }
        let mut request = p["request"].clone(); request["unknown"] = json!(true);
        call(&f, &f.root_token, Method::PUT, &path, request, StatusCode::BAD_REQUEST).await?;
        let mut request = p["request"].clone(); request["endPositionAssignmentIds"] = json!([Uuid::now_v7()]);
        call(&f, &f.root_token, Method::PUT, &path, request, StatusCode::CONFLICT).await?;
        call(&f, &f.root_token, Method::GET, "/api/permission-options?kind=roles", Value::Null, StatusCode::BAD_REQUEST).await?;
        // A preview is tied to the target identity generation as well as the actor.
        sqlx::query("UPDATE memberships SET identity_version=identity_version+1 WHERE id=$1").bind(member).execute(&db.pool).await?;
        save(&f, member, Kind::Departments, &p, StatusCode::CONFLICT).await?;
        let p = preview(&f, &f.root_token, member, f.org, Kind::Departments,
            vec![item(Kind::Departments, f.departments[0])], StatusCode::OK).await?;
        sqlx::query("UPDATE departments SET name=name||'-changed' WHERE id=$1").bind(f.departments[0]).execute(&db.pool).await?;
        save(&f, member, Kind::Departments, &p, StatusCode::CONFLICT).await?;
        let p = preview(&f, &f.root_token, member, f.org, Kind::Departments,
            vec![item(Kind::Departments, f.departments[0])], StatusCode::OK).await?;
        sqlx::query("UPDATE permission_change_previews SET expires_at=clock_timestamp()-interval '1 second'").execute(&db.pool).await?;
        save(&f, member, Kind::Departments, &p, StatusCode::CONFLICT).await?;
        // Two independent intents based on the same version cannot both commit.
        let p1 = preview(&f, &f.root_token, member, f.org, Kind::Departments,
            vec![item(Kind::Departments, f.departments[0])], StatusCode::OK).await?;
        let p2 = preview(&f, &f.root_token, member, f.org, Kind::Departments,
            vec![item(Kind::Departments, f.departments[1])], StatusCode::OK).await?;
        let send = |p: Value| {
            let app = f.app.clone(); let token = f.root_token.clone(); let path = path.clone();
            async move {
                app.oneshot(HttpRequest::builder().method(Method::PUT).uri(path)
                    .header("Authorization", format!("Bearer {token}"))
                    .header("Content-Type", "application/json")
                    .body(Body::from(p["request"].to_string()))?).await.map_err(anyhow::Error::from)
            }
        };
        let (a,b) = tokio::join!(send(p1.clone()), send(p2.clone()));
        let (a,b) = (a?.status(), b?.status());
        ensure!((a == StatusCode::OK && b == StatusCode::CONFLICT) || (b == StatusCode::OK && a == StatusCode::CONFLICT));
        let winner = if a == StatusCode::OK { p1 } else { p2 };
        let mut changed = winner.clone(); changed["request"]["reason"] = json!("changed intent");
        save(&f, member, Kind::Departments, &changed, StatusCode::CONFLICT).await?;
        let audits:i64 = sqlx::query_scalar("SELECT count(*) FROM audit_logs WHERE action='MEMBERSHIP_RELATION_CHANGE'").fetch_one(&db.pool).await?;
        save(&f, member, Kind::Departments, &winner, StatusCode::OK).await?;
        let repeated:i64 = sqlx::query_scalar("SELECT count(*) FROM audit_logs WHERE action='MEMBERSHIP_RELATION_CHANGE'").fetch_one(&db.pool).await?;
        ensure!(audits == 1 && repeated == audits);
        let operation = winner["request"]["operationId"].as_str().context("operation")?;
        call(&f, &f.manager_token, Method::GET, &format!("/api/permission-operations/{operation}"), Value::Null, StatusCode::NOT_FOUND).await?;
        call(&f, &f.root_token, Method::PUT, &format!("/api/users/{}/memberships", f.users[0]), json!({"items":[]}), StatusCode::NOT_FOUND).await?;
        call(&f, &f.root_token, Method::POST, "/api/memberships", json!({"userId":f.users[0],"organizationId":f.org,"memberType":"EMPLOYEE","departmentId":f.departments[0],"position":"","accountBindingConfirmed":true,"bindingSource":"test","reason":"test"}), StatusCode::BAD_REQUEST).await?;
        // Every object must be from the exact target directory, including disabled new links.
        let mut foreign = item(Kind::Departments, f.child_departments[0]); foreign["status"] = json!("DISABLED");
        preview(&f, &f.root_token, member, f.org, Kind::Departments, vec![foreign], StatusCode::BAD_REQUEST).await?;
        // One position in eight different departments consumes eight assignment slots.
        let p = preview(&f, &f.root_token, f.members[1], f.org, Kind::Departments,
            f.departments.iter().take(8).map(|id| item(Kind::Departments, *id)).collect(), StatusCode::OK).await?;
        save(&f, f.members[1], Kind::Departments, &p, StatusCode::OK).await?;
        let mut appointments:Vec<_> = f.departments.iter().take(8).map(|id| {
            let mut row = item(Kind::Positions, f.positions[0]); row["departmentId"] = json!(id); row
        }).collect();
        let p = preview(&f, &f.root_token, f.members[1], f.org, Kind::Positions, appointments.clone(), StatusCode::OK).await?;
        save(&f, f.members[1], Kind::Positions, &p, StatusCode::OK).await?;
        appointments.push(item(Kind::Positions, f.positions[0]));
        preview(&f, &f.root_token, f.members[1], f.org, Kind::Positions, appointments, StatusCode::BAD_REQUEST).await?;
        // Self expansion is denied; shrinking a pre-existing source remains legal.
        let manager:Uuid = sqlx::query_scalar("SELECT id FROM memberships WHERE user_id=$1 AND organization_id=$2 AND member_type='EMPLOYEE'").bind(f.manager).bind(f.org).fetch_one(&db.pool).await?;
        preview(&f, &f.manager_token, manager, f.org, Kind::Departments,
            vec![item(Kind::Departments, f.departments[0])], StatusCode::FORBIDDEN).await?;
        let id = Uuid::now_v7();
        sqlx::query("INSERT INTO membership_departments(id,membership_id,organization_id,department_id,valid_from) VALUES($1,$2,$3,$4,'2026-01-01T00:00:00Z')").bind(id).bind(manager).bind(f.org).bind(f.departments[0]).execute(&db.pool).await?;
        let mut row = item(Kind::Departments, f.departments[0]); row["id"] = json!(id); row["validUntil"] = json!("2090-01-01T00:00:00Z");
        sqlx::query("UPDATE departments SET status='DISABLED' WHERE id=$1").bind(f.departments[0]).execute(&db.pool).await?;
        let shrink = preview(&f, &f.manager_token, manager, f.org, Kind::Departments, vec![row], StatusCode::OK).await?;
        call(&f, &f.manager_token, Method::PUT, &format!("/api/memberships/{manager}/departments"), shrink["request"].clone(), StatusCode::OK).await?;
        Ok(())
    }.await;
    db.finish(result).await
}

#[path = "../data_policies/integration_tests.rs"]
mod phase05;

#[tokio::test]
#[ignore = "requires owned phase03 PostgreSQL cluster"]
async fn phase09_legacy_routes_remain_retired_when_management_disabled() -> Result<()> {
    let db = Database::create().await?;
    let result = async {
        let mut f = fixture(&db.pool).await?;
        let mut config = (*f.state.config).clone();
        config.membership_relations_enabled = false;
        f.app = crate::routes::api_router().with_state(crate::sso_test_fixture::state(
            db.pool.clone(),
            Arc::new(config),
        ));
        for (method, path) in [
            (Method::GET, format!("/api/users/{}/roles", f.users[0])),
            (Method::PUT, format!("/api/users/{}/roles", f.users[0])),
            (Method::GET, format!("/api/roles/{}/users", f.roles[0])),
            (
                Method::PUT,
                format!("/api/users/{}/memberships", f.users[0]),
            ),
            (Method::GET, "/api/data-grants/options".into()),
            (Method::PATCH, "/api/data-grants".into()),
        ] {
            call(
                &f,
                &f.root_token,
                method,
                &path,
                Value::Null,
                StatusCode::NOT_FOUND,
            )
            .await?;
        }
        Ok(())
    }
    .await;
    db.finish(result).await
}

/// Canonical phase09 source fixture; no legacy grants or role links are written.
pub(crate) async fn native_source(
    pool: &PgPool,
    member: Uuid,
    app: Uuid,
    allow: Value,
) -> Result<(Uuid, Uuid)> {
    let mut tx = pool.begin().await?;
    let (org,tenant):(Uuid,Uuid)=sqlx::query_as("SELECT o.id,o.tenant_id FROM memberships m JOIN organizations o ON o.id=m.organization_id WHERE m.id=$1").bind(member).fetch_one(&mut *tx).await?;
    let role = Uuid::now_v7();
    let position = Uuid::now_v7();
    let policy = Uuid::now_v7();
    sqlx::query("INSERT INTO roles(id,tenant_id,organization_id,name) VALUES($1,$2,$3,'reader')")
        .bind(role)
        .bind(tenant)
        .bind(org)
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO role_menus(role_id,menu_id) SELECT $1,id FROM menus WHERE application_id=$2 AND permission='system:user'").bind(role).bind(app).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO membership_roles(id,membership_id,tenant_id,organization_id,role_id,valid_from) VALUES($1,$2,$3,$4,$5,now()-interval '1 minute')").bind(Uuid::now_v7()).bind(member).bind(tenant).bind(org).bind(role).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO positions(id,organization_id,name,code) VALUES($1,$2,'reader',$3)")
        .bind(position)
        .bind(org)
        .bind(position.simple().to_string())
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO membership_position_assignments(id,membership_id,organization_id,position_id,valid_from) VALUES($1,$2,$3,$4,now()-interval '1 minute')").bind(Uuid::now_v7()).bind(member).bind(org).bind(position).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO data_policies(id,organization_id,application_id,name,code,draft) VALUES($1,$2,$3,'reader',$4,'[]')").bind(policy).bind(org).bind(app).bind(policy.simple().to_string()).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO data_policy_revisions(policy_id,version,name,code) VALUES($1,1,'reader','reader')").bind(policy).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO data_policy_rules(policy_id,version,resource,action,allow) VALUES($1,1,'employee-member','read',$2)").bind(policy).bind(allow).execute(&mut *tx).await?;
    sqlx::query("UPDATE data_policies SET published_version=1 WHERE id=$1")
        .bind(policy)
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO position_data_policies(position_id,policy_id,organization_id) VALUES($1,$2,$3)").bind(position).bind(policy).bind(org).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok((role, policy))
}

#[path = "phase11_tests.rs"]
mod phase11;

#[path = "phase12_tests.rs"]
mod phase12;
