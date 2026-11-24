//! Permission integration on an explicitly owned cluster, not a product login endpoint.
use super::*;

fn organization_scope() -> Value {
    json!({"anyOf":[{"allOf":[{"type":"ORGANIZATION_RELATION","relation":"CURRENT_ORG_SUBTREE"}]}]})
}
async fn setup(pool: &PgPool) -> Result<(Fixture, Uuid, [String; 3])> {
    let f = fixture(pool).await?;
    let app: Uuid = sqlx::query_scalar("SELECT id FROM applications WHERE code='system'")
        .fetch_one(pool)
        .await?;
    native_source(pool, f.members[0], app, organization_scope()).await?;
    // Same public role and position for two different members; never clone personal state.
    sqlx::query("INSERT INTO membership_roles(id,membership_id,organization_id,tenant_id,role_id,valid_from) SELECT $1,$2,organization_id,tenant_id,role_id,valid_from FROM membership_roles WHERE membership_id=$3").bind(Uuid::now_v7()).bind(f.members[1]).bind(f.members[0]).execute(pool).await?;
    sqlx::query("INSERT INTO membership_position_assignments(id,membership_id,organization_id,position_id,valid_from) SELECT $1,$2,organization_id,position_id,valid_from FROM membership_position_assignments WHERE membership_id=$3").bind(Uuid::now_v7()).bind(f.members[1]).bind(f.members[0]).execute(pool).await?;
    // Disjoint logical operations from a second shared role form a union.
    sqlx::query("INSERT INTO role_menus(role_id,menu_id) SELECT $1,id FROM menus WHERE permission='system:department'").bind(f.roles[0]).execute(pool).await?;
    for member in [f.members[0], f.members[1]] {
        sqlx::query("INSERT INTO membership_roles(id,membership_id,organization_id,tenant_id,role_id,valid_from) VALUES($1,$2,$3,$4,$5,now()-interval '1 minute')").bind(Uuid::now_v7()).bind(member).bind(f.org).bind(f.tenant).bind(f.roles[0]).execute(pool).await?;
    }
    let a = crate::sso_test_fixture::token(pool, f.users[0], f.tenant, f.org, SECRET).await?;
    let b = crate::sso_test_fixture::token(pool, f.users[1], f.tenant, f.org, SECRET).await?;
    let child = crate::sso_test_fixture::token(pool, f.users[0], f.tenant, f.child, SECRET).await?;
    Ok((f, app, [a, b, child]))
}
async fn list(f: &Fixture, token: &str, status: StatusCode) -> Result<Value> {
    call(
        f,
        token,
        Method::GET,
        "/api/memberships?memberType=EMPLOYEE",
        Value::Null,
        status,
    )
    .await
}
async fn customize(
    f: &Fixture,
    member: Uuid,
    exclusions: Value,
    restrictions: Value,
) -> Result<Value> {
    let path = format!("/api/memberships/{member}/customizations");
    let old = call(
        f,
        &f.root_token,
        Method::GET,
        &path,
        Value::Null,
        StatusCode::OK,
    )
    .await?;
    let request = json!({"expectedVersion":old["version"],"operationId":Uuid::now_v7(),"reason":"phase11 closed loop","functionExclusions":exclusions,"dataRestrictions":restrictions});
    let review = call(
        f,
        &f.root_token,
        Method::POST,
        &format!("{path}/preview"),
        request,
        StatusCode::OK,
    )
    .await?;
    call(
        f,
        &f.root_token,
        Method::PUT,
        &path,
        review["request"].clone(),
        StatusCode::OK,
    )
    .await
}

#[tokio::test]
#[ignore = "requires owned PERMISSIONS_PHASE03 cluster"]
async fn phase11_same_sources_live_requests_persistent_restrictions_and_expiry() -> Result<()> {
    let db = Database::create().await?;
    let result=async {
        let (f,app,[a,b,child])=setup(&db.pool).await?;
        let cr_path=format!("/api/memberships/{}/customizations",f.members[0]);
        let cr=call(&f,&f.root_token,Method::GET,&cr_path,Value::Null,StatusCode::OK).await?;
        let full=json!({"expectedVersion":cr["version"],"operationId":Uuid::now_v7(),"reason":"negative protocol","functionExclusions":[],"dataRestrictions":[]});
        for field in ["functionExclusions","dataRestrictions"] {
            let mut missing=full.clone();missing.as_object_mut().context("body")?.remove(field);
            call(&f,&f.root_token,Method::POST,&format!("{cr_path}/preview"),missing,StatusCode::BAD_REQUEST).await?;
        }
        for field in ["protocolVersion","resourceDomain","sql"] {
            let mut unknown=full.clone();unknown[field]=json!("untrusted");
            call(&f,&f.root_token,Method::POST,&format!("{cr_path}/preview"),unknown,StatusCode::BAD_REQUEST).await?;
        }
        let permissions=call(&f,&a,Method::GET,&format!("/api/auth/permissions?applicationId={app}"),Value::Null,StatusCode::OK).await?;
        ensure!(permissions["permissions"].as_array().context("permissions")?.contains(&json!("system:user")) && permissions["permissions"].as_array().context("permissions")?.contains(&json!("system:department")));
        let baseline=list(&f,&a,StatusCode::OK).await?;
        ensure!(baseline["total"].as_i64().unwrap_or(0)>=3);
        ensure!(list(&f,&b,StatusCode::OK).await?["total"]==baseline["total"]);
        list(&f,&child,StatusCode::FORBIDDEN).await?; // same account, different organization member
        call(&f,&a,Method::GET,&format!("/api/memberships/{}/customizations",f.members[1]),Value::Null,StatusCode::FORBIDDEN).await?;
        let self_only=json!({"anyOf":[{"allOf":[{"type":"SUBJECT_RELATION","relation":"MEMBER_SELF"}]}]});
        let saved=customize(&f,f.members[0],json!([]),json!([{"applicationId":app,"resource":"employee-member","action":"read","disabled":false,"retain":self_only,"exclude":null}])).await?;
        let narrow=list(&f,&a,StatusCode::OK).await?;
        ensure!(narrow["total"]==1 && narrow["records"][0]["id"]==json!(f.members[0]));
        call(&f,&a,Method::GET,&format!("/api/memberships/{}",f.members[1]),Value::Null,StatusCode::NOT_FOUND).await?;
        ensure!(list(&f,&b,StatusCode::OK).await?["total"]==baseline["total"]);
        // Add a second public role/position source after saving: retain still wins.
        sqlx::query("UPDATE roles SET name='first reader' WHERE organization_id=$1 AND name='reader'").bind(f.org).execute(&db.pool).await?;
        sqlx::query("UPDATE positions SET name='first reader' WHERE organization_id=$1 AND name='reader'").bind(f.org).execute(&db.pool).await?;
        native_source(&db.pool,f.members[0],app,organization_scope()).await?;
        ensure!(list(&f,&a,StatusCode::OK).await?["total"]==1);
        let fresh=call(&f,&f.root_token,Method::GET,&format!("/api/memberships/{}/customizations",f.members[0]),Value::Null,StatusCode::OK).await?;
        ensure!(fresh["version"]!=saved["version"] && fresh["configuration"]==saved["configuration"]);
        sqlx::query("UPDATE membership_position_assignments SET status='DISABLED' WHERE membership_id=$1").bind(f.members[0]).execute(&db.pool).await?;
        ensure!(list(&f,&a,StatusCode::OK).await?["total"]==0);
        let dormant=call(&f,&f.root_token,Method::GET,&format!("/api/memberships/{}/customizations",f.members[0]),Value::Null,StatusCode::OK).await?;
        ensure!(dormant["sourceStatus"]["dataRestrictions"][0]["dormant"]==true && dormant["configuration"]==saved["configuration"]);
        sqlx::query("UPDATE membership_position_assignments SET status='ENABLED' WHERE membership_id=$1").bind(f.members[0]).execute(&db.pool).await?;
        ensure!(list(&f,&a,StatusCode::OK).await?["total"]==1);
        let function:Uuid=sqlx::query_scalar("SELECT id FROM application_permissions WHERE application_id=$1 AND code='system:user'").bind(app).fetch_one(&db.pool).await?;
        customize(&f,f.members[0],json!([{"applicationId":app,"permissionId":function}]),json!([])).await?;
        list(&f,&a,StatusCode::FORBIDDEN).await?;
        // Same AppState cache must not keep menus/roles from before the change.
        let menus=call(&f,&a,Method::GET,&format!("/api/auth/menus?applicationId={app}"),Value::Null,StatusCode::OK).await?;
        ensure!(!menus.to_string().contains("system:user"));
        customize(&f,f.members[0],json!([]),json!([])).await?;
        ensure!(list(&f,&a,StatusCode::OK).await?["total"]==baseline["total"]);
        sqlx::query("UPDATE membership_position_assignments SET valid_until=clock_timestamp()+interval '1 second' WHERE membership_id=$1").bind(f.members[0]).execute(&db.pool).await?;
        let expiry:chrono::DateTime<Utc>=sqlx::query_scalar("SELECT max(valid_until) FROM membership_position_assignments WHERE membership_id=$1").bind(f.members[0]).fetch_one(&db.pool).await?;
        // Database-generated deadline, wait until the measured boundary rather than a guessed delay.
        while Utc::now()<=expiry {tokio::time::sleep(Duration::from_millis(30)).await;}
        ensure!(list(&f,&a,StatusCode::OK).await?["total"]==0);
        ensure!(list(&f,&b,StatusCode::OK).await?["total"]==baseline["total"]);
        let audits:i64=sqlx::query_scalar("SELECT count(*) FROM audit_logs WHERE action='MEMBERSHIP_CUSTOMIZATION_CHANGE'").fetch_one(&db.pool).await?;
        ensure!(audits==3);
        println!("phase11 evidence: same-source isolation, retain survives new source, dormant persistence, role exclusion/cache invalidation, measured expiry, three transactional audits: PASS");
        Ok(())
    }.await;
    db.finish(result).await
}

#[tokio::test]
#[ignore = "requires owned PERMISSIONS_PHASE03 cluster"]
async fn phase11_root_uniqueness_and_real_platform_common_boundary() -> Result<()> {
    let db = Database::create().await?;
    let result=async {
        let f=fixture(&db.pool).await?;
        call(&f,&f.root_token,Method::GET,"/api/platform/settings",Value::Null,StatusCode::OK).await?;
        call(&f,&f.manager_token,Method::GET,"/api/platform/settings",Value::Null,StatusCode::FORBIDDEN).await?;
        call(&f,&f.child_token,Method::GET,"/api/platform/settings",Value::Null,StatusCode::FORBIDDEN).await?;
        let insert=||sqlx::query("INSERT INTO organizations(id,tenant_id,name) VALUES($1,$2,'illegal second root')").bind(Uuid::now_v7()).bind(f.tenant).execute(&db.pool);
        let (a,b)=tokio::join!(insert(),insert());ensure!(a.is_err() && b.is_err());
        ensure!(sqlx::query("UPDATE organizations SET parent_id=NULL WHERE id=$1").bind(f.child).execute(&db.pool).await.is_err());
        let roots:i64=sqlx::query_scalar("SELECT count(*) FROM organizations WHERE tenant_id=$1 AND parent_id IS NULL").bind(f.tenant).fetch_one(&db.pool).await?;ensure!(roots==1);
        let (member,org):(Uuid,Uuid)=sqlx::query_as("SELECT m.id,m.organization_id FROM memberships m JOIN organizations o ON o.id=m.organization_id JOIN tenants t ON t.id=o.tenant_id WHERE t.is_platform AND m.member_type='EMPLOYEE'").fetch_one(&db.pool).await?;
        let permission:Uuid=sqlx::query_scalar("SELECT id FROM application_permissions WHERE code='system:settings'").fetch_one(&db.pool).await?;
        let app:Uuid=sqlx::query_scalar("SELECT application_id FROM application_permissions WHERE id=$1").bind(permission).fetch_one(&db.pool).await?;
        // The platform root's own restriction cannot be restored by itself; seed restriction to test the read boundary.
        sqlx::query("INSERT INTO membership_customizations(membership_id,organization_id) VALUES($1,$2)").bind(member).bind(org).execute(&db.pool).await?;
        sqlx::query("INSERT INTO membership_function_exclusions(membership_id,application_id,permission_id) VALUES($1,$2,$3)").bind(member).bind(app).bind(permission).execute(&db.pool).await?;
        call(&f,&f.root_token,Method::GET,"/api/platform/settings",Value::Null,StatusCode::FORBIDDEN).await?;
        println!("phase11 evidence: unique actual root, concurrent duplicate roots rejected, tenant-root/child platform-common denial, root personal exclusion: PASS");
        Ok(())
    }.await;
    db.finish(result).await
}

#[tokio::test]
#[ignore = "requires owned cluster; run with the explicit phase11 live browser runner"]
async fn phase11_browser_live_bridge() -> Result<()> {
    ensure!(
        std::env::var("PHASE11_LIVE_BROWSER").as_deref() == Ok("1"),
        "explicit live browser invocation required"
    );
    let db = Database::create().await?;
    let result=async {
        let (f,app,tokens)=setup(&db.pool).await?;
        let listener=tokio::net::TcpListener::bind("0.0.0.0:0").await?;
        let port=listener.local_addr()?.port();
        let manifest=json!({"port":port,"app":app,"tenant":f.tenant,"org":f.org,"members":f.members,"tokens":{"root":f.root_token,"a":tokens[0],"b":tokens[1],"child":tokens[2]}});
        let manifest_path="/tmp/phase11-live-bridge.json";
        std::fs::write(manifest_path,manifest.to_string())?;
        let server=tokio::spawn(async move {axum::serve(listener,f.app).await});
        let outcome=tokio::time::timeout(Duration::from_secs(240),async {
            loop { if std::path::Path::new("/tmp/phase11-live-browser.done").exists(){break;} tokio::time::sleep(Duration::from_millis(100)).await; }
        }).await;
        server.abort(); let _=server.await;
        let _=std::fs::remove_file(manifest_path);
        outcome.context("live browser timed out")?;
        let status=std::fs::read_to_string("/tmp/phase11-live-browser.done")?;
        std::fs::remove_file("/tmp/phase11-live-browser.done")?;
        ensure!(status=="PASS","browser did not pass");
        let count:i64=sqlx::query_scalar("SELECT count(*) FROM audit_logs WHERE action='MEMBERSHIP_CUSTOMIZATION_CHANGE'").fetch_one(&db.pool).await?;
        ensure!(count==2,"browser must commit and restore exactly twice");
        println!("phase11 live browser: real router, owned PostgreSQL, normal employees, two persisted authorization audits: PASS");
        Ok(())
    }.await;
    db.finish(result).await
}

#[tokio::test]
#[ignore = "requires owned PERMISSIONS_PHASE03 cluster"]
async fn phase11_department_tree_growth_rename_and_stable_identity() -> Result<()> {
    let db = Database::create().await?;
    let result=async {
        let (f,app,[a,_,_])=setup(&db.pool).await?;
        for (member,dept) in [(f.members[0],f.departments[0]),(f.members[1],f.departments[1])] {
            sqlx::query("INSERT INTO membership_departments(id,membership_id,organization_id,department_id,valid_from) VALUES($1,$2,$3,$4,now()-interval '1 minute')").bind(Uuid::now_v7()).bind(member).bind(f.org).bind(dept).execute(&db.pool).await?;
        }
        let excluded=json!({"anyOf":[{"allOf":[{"type":"DEPARTMENT_SET","target":"MEMBER_DEPARTMENTS","items":[{"id":f.departments[0],"includeDescendants":true}]}]}]});
        let saved=customize(&f,f.members[0],json!([]),json!([{"applicationId":app,"resource":"employee-member","action":"read","disabled":false,"retain":null,"exclude":excluded}])).await?;
        let before=list(&f,&a,StatusCode::OK).await?;
        ensure!(!before["records"].as_array().context("rows")?.iter().any(|r|r["id"]==json!(f.members[0])));
        let manager:Uuid=sqlx::query_scalar("SELECT id FROM memberships WHERE user_id=$1 AND organization_id=$2 AND member_type='EMPLOYEE'").bind(f.manager).bind(f.org).fetch_one(&db.pool).await?;
        ensure!(before["records"].as_array().context("rows")?.iter().any(|r|r["id"]==json!(manager)));
        let next=Uuid::now_v7();
        sqlx::query("INSERT INTO departments(id,organization_id,parent_id,name) VALUES($1,$2,$3,'new descendant')").bind(next).bind(f.org).bind(f.departments[0]).execute(&db.pool).await?;
        sqlx::query("INSERT INTO membership_departments(id,membership_id,organization_id,department_id,valid_from) VALUES($1,$2,$3,$4,now()-interval '1 minute')").bind(Uuid::now_v7()).bind(manager).bind(f.org).bind(next).execute(&db.pool).await?;
        let after=list(&f,&a,StatusCode::OK).await?;
        ensure!(!after["records"].as_array().context("rows")?.iter().any(|r|r["id"]==json!(manager)),"new subtree descendant escaped persistent exclusion");
        sqlx::query("UPDATE departments SET name='renamed stable department' WHERE id=$1").bind(f.departments[0]).execute(&db.pool).await?;
        let fresh=call(&f,&f.root_token,Method::GET,&format!("/api/memberships/{}/customizations",f.members[0]),Value::Null,StatusCode::OK).await?;
        ensure!(fresh["version"]!=saved["version"] && fresh["configuration"]==saved["configuration"]);
        ensure!(!list(&f,&a,StatusCode::OK).await?["records"].as_array().context("rows")?.iter().any(|r|r["id"]==json!(manager)));
        // Same displayed name is a new stable identity, not a replacement of the referenced object.
        let clone=Uuid::now_v7();
        sqlx::query("INSERT INTO departments(id,organization_id,name) VALUES($1,$2,'renamed stable department')").bind(clone).bind(f.org).execute(&db.pool).await?;
        sqlx::query("UPDATE membership_departments SET status='DISABLED' WHERE membership_id=$1").bind(manager).execute(&db.pool).await?;
        sqlx::query("INSERT INTO membership_departments(id,membership_id,organization_id,department_id,valid_from) VALUES($1,$2,$3,$4,now()-interval '1 minute')").bind(Uuid::now_v7()).bind(manager).bind(f.org).bind(clone).execute(&db.pool).await?;
        ensure!(list(&f,&a,StatusCode::OK).await?["records"].as_array().context("rows")?.iter().any(|r|r["id"]==json!(manager)),"same-name new identity inherited old exclusion");
        println!("phase11 evidence: subtree growth remains excluded, rename preserves stable reference, same-name new id independent, no retain permits new unexcluded range: PASS");
        Ok(())
    }.await;
    db.finish(result).await
}
