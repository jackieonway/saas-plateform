//! Fresh canonical bootstrap, real provisioning, and control-plane APIs using a restricted runtime.
use super::*;
use saas_platform_backend::database::{
    bootstrap::initialize_platform, menu_catalog::synchronize_system_menus,
};

async fn request(
    app: &Router,
    token: &str,
    method: Method,
    path: &str,
    body: Value,
    expected: StatusCode,
) -> Result<Value> {
    let r = app
        .clone()
        .oneshot(
            HttpRequest::builder()
                .method(method)
                .uri(path)
                .header("Authorization", format!("Bearer {token}"))
                .header("Content-Type", "application/json")
                .body(Body::from(body.to_string()))?,
        )
        .await?;
    let status = r.status();
    let bytes = to_bytes(r.into_body(), 2 * 1024 * 1024).await?;
    let value: Value = serde_json::from_slice(&bytes)?;
    ensure!(
        status == expected,
        "phase12 {path}: {status}, expected {expected}; {:?}",
        value.get("message")
    );
    Ok(value)
}
async fn sql_file(database: &str, prefix: &str, deployment: Uuid, file: &str) -> Result<()> {
    let socket = format!("{}/socket", std::env::var("PHASE12_OWNED_PG")?);
    let output = tokio::process::Command::new("psql")
        .args([
            "-X",
            "-q",
            "-h",
            &socket,
            "-d",
            database,
            "-v",
            "ON_ERROR_STOP=1",
            "-v",
            &format!("expected_database={database}"),
            "-v",
            &format!("role_prefix={prefix}"),
            "-v",
            &format!("deployment_id={deployment}"),
            "-v",
            "issuer=https://sso-fixture.example.invalid",
            "-f",
            file,
        ])
        .output()
        .await?;
    ensure!(
        output.status.success(),
        "phase12 provisioning {file}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}
async fn review(
    app: &Router,
    root: &str,
    kind: &str,
    target: Value,
    version: Value,
    mut body: Value,
) -> Result<Value> {
    body["expectedVersion"] = version;
    body["operationId"] = json!(Uuid::now_v7());
    body["reason"] = json!("fresh install acceptance");
    request(
        app,
        root,
        Method::POST,
        "/api/permission-previews",
        json!({"kind":kind,"target":target,"request":body}),
        StatusCode::OK,
    )
    .await
}
#[tokio::test]
#[ignore = "requires explicit owned phase03 cluster and PHASE12_OWNED_PG"]
async fn phase12_fresh_bootstrap_restricted_runtime_complete_permission_chain() -> Result<()> {
    let db = Database::create().await?;
    let result=async {
        let empty:i64=sqlx::query_scalar("SELECT count(*) FROM users").fetch_one(&db.pool).await?;ensure!(empty==0);
        let boot=initialize_platform(&db.pool,"phase12-admin","Phase12-Only-Fixture-Pass9!").await?;
        ensure!(boot.created);
        let again=initialize_platform(&db.pool,"phase12-admin","Phase12-Other-Fixture-Pass9!").await?;
        ensure!(!again.created && boot.admin_id==again.admin_id);
        ensure!(synchronize_system_menus(&db.pool).await?==Default::default(),"fresh catalog must already match");
        let (history,regions):(i64,i64)=sqlx::query_as("SELECT (SELECT count(*) FROM _sqlx_migrations WHERE version=1 AND success),(SELECT count(*) FROM regions)").fetch_one(&db.pool).await?;
        ensure!(history==1 && regions==665923);
        for permission in ["system:data-policy:read","system:data-policy:write","system:data-policy:publish","system:position:data-policy","system:position:assign","system:member-customization:read","system:member-customization:write","system:effective-authorization:read"] {
            let n:i64=sqlx::query_scalar("SELECT count(*) FROM menus m JOIN role_menus rm ON rm.menu_id=m.id JOIN roles r ON r.id=rm.role_id WHERE r.code='super_admin' AND r.organization_id=$1 AND m.permission=$2").bind(boot.organization_id).bind(permission).fetch_one(&db.pool).await?;ensure!(n==1,"bootstrap missing sensitive operation {permission}");
        }
        let (menu_count,role_grants,permission_catalog,default_relations,default_policy_links):(i64,i64,i64,i64,i64)=sqlx::query_as("SELECT
            (SELECT count(*) FROM menus),
            (SELECT count(*) FROM role_menus rm JOIN roles r ON r.id=rm.role_id WHERE r.code='super_admin' AND r.organization_id=$1),
            (SELECT count(DISTINCT application_id||':'||permission) FROM menus WHERE COALESCE(permission,'')<>'' AND type IN ('MENU','BUTTON')),
            (SELECT count(*) FROM membership_roles mr JOIN membership_position_assignments mpa ON mpa.membership_id=mr.membership_id WHERE mr.membership_id=(SELECT id FROM memberships WHERE user_id=$2)),
            (SELECT count(*) FROM position_data_policies pdp JOIN positions p ON p.id=pdp.position_id WHERE p.code='platform-admin' AND pdp.organization_id=$1)").bind(boot.organization_id).bind(boot.admin_id).fetch_one(&db.pool).await?;
        ensure!(menu_count==role_grants,"super admin must own every initialized menu");
        ensure!(permission_catalog>0,"bootstrap must initialize the permission catalog");
        ensure!(default_relations==1,"bootstrap admin must own the default role and position assignment");
        ensure!(default_policy_links==1,"bootstrap position must own the default data policy");
        let app_id:Uuid=sqlx::query_scalar("SELECT id FROM applications WHERE code='system'").fetch_one(&db.pool).await?;
        let user=Uuid::now_v7();let member=Uuid::now_v7();let role=Uuid::now_v7();let position=Uuid::now_v7();
        // Only identity/directory fixture facts; all public permission relationships below go through real APIs.
        sqlx::query("INSERT INTO users(id,username,password_hash) VALUES($1,'phase12-reader','fixture-not-for-login')").bind(user).execute(&db.pool).await?;
        sqlx::query("INSERT INTO memberships(id,user_id,organization_id,member_type) VALUES($1,$2,$3,'EMPLOYEE')").bind(member).bind(user).bind(boot.organization_id).execute(&db.pool).await?;
        sqlx::query("INSERT INTO roles(id,tenant_id,organization_id,name,code) VALUES($1,$2,$3,'普通读取','phase12_reader')").bind(role).bind(boot.tenant_id).bind(boot.organization_id).execute(&db.pool).await?;
        sqlx::query("INSERT INTO role_menus(role_id,menu_id) SELECT $1,id FROM menus WHERE permission='system:user'").bind(role).execute(&db.pool).await?;
        sqlx::query("INSERT INTO positions(id,organization_id,name,code) VALUES($1,$2,'普通读取岗位','phase12_reader')").bind(position).bind(boot.organization_id).execute(&db.pool).await?;
        let root=crate::sso_test_fixture::token(&db.pool,boot.admin_id,boot.tenant_id,boot.organization_id,SECRET).await?;
        let reader=crate::sso_test_fixture::token(&db.pool,user,boot.tenant_id,boot.organization_id,SECRET).await?;
        let prefix=format!("p12_{}",&Uuid::now_v7().simple().to_string()[..12]);let deployment=Uuid::now_v7();
        sqlx::query(&format!("COMMENT ON DATABASE \"{}\" IS 'identity-deployment/1/{deployment}'",db.name)).execute(&db.pool).await?;
        sql_file(&db.name,&prefix,deployment,"ops/identity-deployment/create-roles.sql").await?;
        sql_file(&db.name,&prefix,deployment,"ops/identity-deployment/provision.sql").await?;
        sql_file(&db.name,&prefix,deployment,"ops/identity-deployment/verify.sql").await?;
        let opt=PgConnectOptions::from_str(&std::env::var("PERMISSIONS_PHASE03_TEST_DATABASE_URL")?)?.database(&db.name).username(&format!("{prefix}_platform_runtime"));
        let runtime=PgPoolOptions::new().max_connections(8).connect_with(opt).await?;
        let runtime_result=async {
            ensure!(sqlx::query("SELECT id FROM auth_clients").fetch_all(&runtime).await.is_err());
            ensure!(sqlx::query("SELECT password_hash FROM users").fetch_all(&runtime).await.is_err());
            ensure!(sqlx::query("CREATE TABLE phase12_illegal_ddl(id int)").execute(&runtime).await.is_err());
            let ddl:(bool,bool)=sqlx::query_as("SELECT has_schema_privilege(current_user,'public','CREATE'),has_database_privilege(current_user,current_database(),'TEMP')").fetch_one(&runtime).await?;ensure!(ddl==(false,false));
            let config=crate::config::Config::from_values(&HashMap::from([
                ("APP_ENV".into(),"test".into()),("DATABASE_URL".into(),"postgresql://unused/phase12".into()),("JWT_SECRET".into(),SECRET.into()),("MEMBERSHIP_LIFECYCLE_ENABLED".into(),"true".into()),("MEMBERSHIP_RELATIONS_ENABLED".into(),"true".into()),
                ("DATA_GRANT_POLICY".into(),json!({"applications":[],"managementScopes":[{"tenantId":boot.tenant_id,"organizationId":boot.organization_id,"includeDescendants":true,"read":true,"write":true}]}).to_string())
            ]))?;
            // The identity proof fixture represents the remote authority, not a privileged platform connection.
            let proof=crate::sso_test_fixture::state(db.pool.clone(),Arc::new(config));
            let mut state=AppState::new(runtime.clone(),proof.config.clone());state.bff_transport=proof.bff_transport.clone();
            let app=crate::routes::api_router().with_state(state);
            for (kind,id) in [(Kind::Roles,role),(Kind::Positions,position)] {
                let path=format!("/api/memberships/{member}/{}",kind.as_str());
                let old=request(&app,&root,Method::GET,&path,Value::Null,StatusCode::OK).await?;
                let p=review(&app,&root,kind.as_str(),json!({"tenantId":boot.tenant_id,"organizationId":boot.organization_id,"membershipId":member}),old["version"].clone(),json!({"items":[item(kind,id)]})).await?;
                request(&app,&root,Method::PUT,&path,p["request"].clone(),StatusCode::OK).await?;
            }
            let baseline=request(&app,&reader,Method::GET,"/api/memberships?memberType=EMPLOYEE",Value::Null,StatusCode::OK).await?;ensure!(baseline["total"]==0,"function alone must not grant data");
            let options=request(&app,&root,Method::GET,&format!("/api/data-policies?organizationId={}",boot.organization_id),Value::Null,StatusCode::OK).await?;
            let rules=json!([{"resource":"employee-member","action":"read","allow":{"anyOf":[{"allOf":[{"type":"ORGANIZATION_RELATION","relation":"CURRENT_ORG"}]}]}}]);
            let p=review(&app,&root,"policy-create",json!(boot.organization_id),options["version"].clone(),json!({"organizationId":boot.organization_id,"applicationId":app_id,"name":"新安装读取","code":"phase12_read","rules":rules})).await?;
            let created=request(&app,&root,Method::POST,"/api/data-policies",p["request"].clone(),StatusCode::OK).await?;
            let policy=created["policyId"].as_str().context("policy id")?;
            let old=request(&app,&root,Method::GET,&format!("/api/data-policies/{policy}"),Value::Null,StatusCode::OK).await?;
            let p=review(&app,&root,"policy-publish",json!(policy),old["version"].clone(),json!({"draftVersion":1})).await?;
            request(&app,&root,Method::POST,&format!("/api/data-policies/{policy}/publish"),p["request"].clone(),StatusCode::OK).await?;
            let old=request(&app,&root,Method::GET,&format!("/api/positions/{position}/data-policies"),Value::Null,StatusCode::OK).await?;
            let p=review(&app,&root,"policy-links",json!(position),old["version"].clone(),json!({"policyIds":[policy]})).await?;
            request(&app,&root,Method::PUT,&format!("/api/positions/{position}/data-policies"),p["request"].clone(),StatusCode::OK).await?;
            let visible=request(&app,&reader,Method::GET,"/api/memberships?memberType=EMPLOYEE",Value::Null,StatusCode::OK).await?;ensure!(visible["total"]==2);
            request(&app,&reader,Method::GET,"/api/platform/settings",Value::Null,StatusCode::FORBIDDEN).await?;
            request(&app,&reader,Method::GET,&format!("/api/memberships/{member}/customizations"),Value::Null,StatusCode::FORBIDDEN).await?;
            let path=format!("/api/memberships/{member}/customizations");
            let old=request(&app,&root,Method::GET,&path,Value::Null,StatusCode::OK).await?;
            let p=request(&app,&root,Method::POST,&format!("{path}/preview"),json!({"expectedVersion":old["version"],"operationId":Uuid::now_v7(),"reason":"安装验收收缩","functionExclusions":[],"dataRestrictions":[{"applicationId":app_id,"resource":"employee-member","action":"read","disabled":true,"retain":null,"exclude":null}]}),StatusCode::OK).await?;
            let saved=request(&app,&root,Method::PUT,&path,p["request"].clone(),StatusCode::OK).await?;
            ensure!(request(&app,&reader,Method::GET,"/api/memberships?memberType=EMPLOYEE",Value::Null,StatusCode::OK).await?["total"]==0);
            let explanation=request(&app,&root,Method::GET,&format!("/api/memberships/{member}/effective-authorization"),Value::Null,StatusCode::OK).await?;
            ensure!(explanation["applications"].as_array().context("explanation")?.iter().any(|a|a["applicationId"]==json!(app_id)&&a["resources"]["employee-member"]["read"]["disabled"]==true));
            let counts:(i64,i64,i64)=sqlx::query_as("SELECT (SELECT count(*) FROM audit_logs WHERE action='MEMBERSHIP_RELATION_CHANGE'),(SELECT count(*) FROM audit_logs WHERE action='DATA_POLICY_CHANGE'),(SELECT count(*) FROM audit_logs WHERE action='MEMBERSHIP_CUSTOMIZATION_CHANGE')").fetch_one(&runtime).await?;
            ensure!(counts==(2,3,1));
            println!("phase12: canonical bootstrap idempotent; regions={regions}; sensitive operations=8; roles/provision/verify PASS; runtime no DDL/no auth secrets; real API chain 0->2->0; audits={counts:?}; customization revision={} version={}",saved["revision"],saved["version"]);
            Ok(())
        }.await;
        runtime.close().await;
        runtime_result
    }.await;
    db.finish(result).await
}
