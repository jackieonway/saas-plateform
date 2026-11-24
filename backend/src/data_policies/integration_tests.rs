use super::*;

async fn snapshot(f: &Fixture, token: &str, id: Uuid, position: bool) -> Result<Value> {
    call(
        f,
        token,
        Method::GET,
        &if position {
            format!("/api/positions/{id}/data-policies")
        } else {
            format!("/api/data-policies/{id}")
        },
        Value::Null,
        StatusCode::OK,
    )
    .await
}
async fn preview(
    f: &Fixture,
    kind: &str,
    target: Uuid,
    version: Value,
    body: Value,
) -> Result<Value> {
    let mut request = body;
    request["expectedVersion"] = version;
    request["operationId"] = json!(Uuid::now_v7());
    request["reason"] = json!("阶段5隔离验证");
    call(
        f,
        &f.root_token,
        Method::POST,
        "/api/permission-previews",
        json!({"kind":format!("policy-{kind}"),"target":target,"request":request}),
        StatusCode::OK,
    )
    .await
}
async fn save(
    f: &Fixture,
    kind: &str,
    target: Uuid,
    review: &Value,
    expected: StatusCode,
) -> Result<Value> {
    let (method, path) = match kind {
        "create" => (Method::POST, "/api/data-policies".into()),
        "publish" => (Method::POST, format!("/api/data-policies/{target}/publish")),
        "links" => (
            Method::PUT,
            format!("/api/positions/{target}/data-policies"),
        ),
        _ => (Method::PUT, format!("/api/data-policies/{target}/{kind}")),
    };
    call(
        f,
        &f.root_token,
        method,
        &path,
        review["request"].clone(),
        expected,
    )
    .await
}
fn rules() -> Value {
    json!([{"resource":"employee-member","action":"read","allow":{"anyOf":[{"allOf":[{"type":"ORGANIZATION_RELATION","relation":"CURRENT_ORG"}]}]}}])
}

#[tokio::test]
#[ignore = "requires task-owned phase03 cluster; shared isolated harness"]
async fn phase05_policy_lifecycle_immutability_scopes_audit_and_recovery() -> Result<()> {
    let db = Database::create().await?;
    let result=async {
        let mut f=fixture(&db.pool).await?;
        let app:Uuid=sqlx::query_scalar("SELECT id FROM applications WHERE code='system'").fetch_one(&db.pool).await?;
        let options=call(&f,&f.root_token,Method::GET,&format!("/api/data-policies?organizationId={}",f.org),Value::Null,StatusCode::OK).await?;
        let review=preview(&f,"create",f.org,options["version"].clone(),json!({"organizationId":f.org,"applicationId":app,"name":"员工只读","code":"employee-read","rules":rules()})).await?;
        let created=save(&f,"create",f.org,&review,StatusCode::OK).await?;
        let policy:Uuid=created["policyId"].as_str().context("policy id")?.parse()?;
        let repeated=save(&f,"create",f.org,&review,StatusCode::OK).await?;ensure!(created==repeated,"idempotent operation differs");
        let recovered=call(&f,&f.root_token,Method::GET,&format!("/api/permission-operations/{}",review["request"]["operationId"].as_str().unwrap()),Value::Null,StatusCode::OK).await?;ensure!(recovered==created);
        let read=snapshot(&f,&f.root_token,policy,false).await?;
        ensure!(read["publishedRevisions"]==json!([]));
        let publish=preview(&f,"publish",policy,read["version"].clone(),json!({"draftVersion":1})).await?;
        save(&f,"publish",policy,&publish,StatusCode::OK).await?;
        let revision:Value=sqlx::query_scalar("SELECT to_jsonb(r) FROM data_policy_revisions r WHERE policy_id=$1").bind(policy).fetch_one(&db.pool).await?;
        ensure!(sqlx::query("UPDATE data_policy_revisions SET name='tamper' WHERE policy_id=$1").bind(policy).execute(&db.pool).await.is_err());
        ensure!(sqlx::query("UPDATE data_policy_rules SET allow='{}' WHERE policy_id=$1").bind(policy).execute(&db.pool).await.is_err());
        let read=snapshot(&f,&f.root_token,policy,false).await?;
        let draft=preview(&f,"draft",policy,read["version"].clone(),json!({"name":"新草稿","code":"employee-read","rules":[]})).await?;
        save(&f,"draft",policy,&draft,StatusCode::OK).await?;
        let unchanged:Value=sqlx::query_scalar("SELECT to_jsonb(r) FROM data_policy_revisions r WHERE policy_id=$1").bind(policy).fetch_one(&db.pool).await?;ensure!(revision==unchanged,"draft modified publication");
        let read=snapshot(&f,&f.root_token,f.positions[0],true).await?;
        let links=preview(&f,"links",f.positions[0],read["version"].clone(),json!({"policyIds":[policy]})).await?;
        save(&f,"links",f.positions[0],&links,StatusCode::OK).await?;
        let read=snapshot(&f,&f.root_token,policy,false).await?;
        ensure!(read["references"]["positionIds"]==json!([f.positions[0]]));
        let status=preview(&f,"status",policy,read["version"].clone(),json!({"status":"DISABLED"})).await?;save(&f,"status",policy,&status,StatusCode::OK).await?;
        let read=snapshot(&f,&f.root_token,policy,false).await?;
        let status=preview(&f,"status",policy,read["version"].clone(),json!({"status":"ENABLED"})).await?;save(&f,"status",policy,&status,StatusCode::OK).await?;
        // Ordinary organization cannot turn a sensitive write permission into platform-root access.
        call(&f,&f.manager_token,Method::POST,"/api/data-policies",review["request"].clone(),StatusCode::FORBIDDEN).await?;
        let count:i64=sqlx::query_scalar("SELECT count(*) FROM audit_logs WHERE action='DATA_POLICY_CHANGE'").fetch_one(&db.pool).await?;ensure!(count==6,"unexpected audit count {count}");
        let child_read=snapshot(&f,&f.root_token,f.child_positions[0],true).await?;
        let bad_link= json!({"kind":"policy-links","target":f.child_positions[0],"request":{"expectedVersion":child_read["version"],"operationId":Uuid::now_v7(),"reason":"跨组织","policyIds":[policy]}});
        call(&f,&f.root_token,Method::POST,"/api/permission-previews",bad_link,StatusCode::BAD_REQUEST).await?;
        // Exact organization relations are publishable; unsupported projections remain blocked.
        let external=Uuid::now_v7();
        sqlx::query("INSERT INTO applications(id,code,name) VALUES($1,'phase05-external','external')").bind(external).execute(&db.pool).await?;
        let configured=crate::config::Config::from_values(&HashMap::from([
            ("APP_ENV".into(),"test".into()),("DATABASE_URL".into(),"postgresql://unused/phase05".into()),("JWT_SECRET".into(),SECRET.into()),
            ("MEMBERSHIP_LIFECYCLE_ENABLED".into(),"true".into()),("MEMBERSHIP_RELATIONS_ENABLED".into(),"true".into()),
            ("DATA_GRANT_POLICY".into(),json!({"applications":[{"applicationId":external,"capabilities":[{"resource":"ticket","action":"read","scopes":["ORG"]}]}],"managementScopes":[{"tenantId":f.tenant,"organizationId":f.org,"includeDescendants":true,"read":true,"write":true}]}).to_string())
        ]))?;

        let original_app=f.app.clone();
        f.app=crate::routes::api_router().with_state(crate::sso_test_fixture::state(db.pool.clone(),Arc::new(configured)));
        let options=call(&f,&f.root_token,Method::GET,&format!("/api/data-policies?organizationId={}",f.org),Value::Null,StatusCode::OK).await?;
        let external_rule=json!([{"resource":"ticket","action":"read","allow":{"anyOf":[{"allOf":[{"type":"ORGANIZATION_RELATION","relation":"CURRENT_ORG"}]}]}}]);
        let ext_review=preview(&f,"create",f.org,options["version"].clone(),json!({"organizationId":f.org,"applicationId":external,"name":"外部草稿","code":"external","rules":external_rule})).await?;
        let ext=save(&f,"create",f.org,&ext_review,StatusCode::OK).await?;
        let ext_id:Uuid=ext["policyId"].as_str().unwrap().parse()?;
        let ext_read=snapshot(&f,&f.root_token,ext_id,false).await?;
        let compatible=preview(&f,"publish",ext_id,ext_read["version"].clone(),json!({"draftVersion":1})).await?;
        save(&f,"publish",ext_id,&compatible,StatusCode::OK).await?;
        let ext_read=snapshot(&f,&f.root_token,ext_id,false).await?;
        let unsupported=json!([{"resource":"ticket","action":"read","allow":{"anyOf":[{"allOf":[{"type":"ORGANIZATION_RELATION","relation":"CURRENT_ORG_SUBTREE"}]}]}}]);
        let draft=preview(&f,"draft",ext_id,ext_read["version"].clone(),json!({"name":"外部草稿","code":"external","rules":unsupported})).await?;
        save(&f,"draft",ext_id,&draft,StatusCode::OK).await?;
        let ext_read=snapshot(&f,&f.root_token,ext_id,false).await?;
        let blocked=json!({"kind":"policy-publish","target":ext_id,"request":{"expectedVersion":ext_read["version"],"operationId":Uuid::now_v7(),"reason":"兼容门禁","draftVersion":2}});
        call(&f,&f.root_token,Method::POST,"/api/permission-previews",blocked,StatusCode::CONFLICT).await?;
        f.app=original_app;
        // Audit failure must roll back both mutation and operation result.
        let read=snapshot(&f,&f.root_token,policy,false).await?;
        let status=preview(&f,"status",policy,read["version"].clone(),json!({"status":"DISABLED"})).await?;
        sqlx::raw_sql("CREATE FUNCTION phase05_audit_fail() RETURNS trigger LANGUAGE plpgsql AS $$BEGIN IF NEW.action='DATA_POLICY_CHANGE' THEN RETURN NULL; END IF; RETURN NEW; END$$; CREATE TRIGGER phase05_audit_fail BEFORE INSERT ON audit_logs FOR EACH ROW EXECUTE FUNCTION phase05_audit_fail()").execute(&db.pool).await?;
        save(&f,"status",policy,&status,StatusCode::INTERNAL_SERVER_ERROR).await?;
        let enabled:String=sqlx::query_scalar("SELECT status FROM data_policies WHERE id=$1").bind(policy).fetch_one(&db.pool).await?;ensure!(enabled=="ENABLED");
        Ok(())
    }.await;
    db.finish(result).await
}
