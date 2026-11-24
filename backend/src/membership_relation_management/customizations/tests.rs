use super::super::tests as fixture;
use super::*;
use anyhow::{ensure, Result};
use axum::http::{Method, StatusCode};

#[test]
fn phase07_complete_payload_and_diff() {
    let app = Uuid::now_v7();
    let request = json!({"expectedVersion":"a".repeat(64),"operationId":Uuid::now_v7(),"reason":"测试","functionExclusions":[],"dataRestrictions":[{"applicationId":app,"resource":"employee-member","action":"read","disabled":true,"retain":{"anyOf":[]},"exclude":null}]});
    let before = Request::parse(request.clone()).unwrap().configuration();
    let mut reduced = request.clone();
    reduced["dataRestrictions"][0]["disabled"] = json!(false);
    reduced["dataRestrictions"][0]["retain"] = Value::Null;
    let diff = model::plan(&before, Request::parse(reduced).unwrap().configuration());
    assert!(diff.may_expand);
    assert_eq!(diff.changes["data"][0]["retainRemoved"], true);
    assert_eq!(diff.changes["data"][0]["disabledAfter"], false);
    assert_eq!(
        model::plan(&before, Configuration::default()).changes["clearsDataRestrictions"],
        true
    );
    for missing in ["functionExclusions", "dataRestrictions"] {
        let mut invalid = request.clone();
        invalid.as_object_mut().unwrap().remove(missing);
        assert!(Request::parse(invalid).is_err());
    }
    let mut invalid = request.clone();
    invalid["dataRestrictions"][0]
        .as_object_mut()
        .unwrap()
        .remove("exclude");
    assert!(Request::parse(invalid).is_err());
    let mut invalid = request.clone();
    invalid["dataRestrictions"] = json!([
        request["dataRestrictions"][0],
        request["dataRestrictions"][0]
    ]);
    assert!(Request::parse(invalid).is_err());
    for condition in [
        json!({"type":"UNKNOWN"}),
        json!({"type":"DEPARTMENT_RELATION","relation":"ASSIGNMENT_DEPARTMENT","target":"MEMBER_DEPARTMENTS"}),
    ] {
        let mut invalid = request.clone();
        invalid["dataRestrictions"][0]["retain"] = json!({"anyOf":[{"allOf":[condition]}]});
        assert!(Request::parse(invalid).is_err());
    }
}

#[test]
fn phase09_review_deadline_is_enforced() {
    let now = chrono::Utc::now();
    assert!(ensure_review_fresh(&json!({"expiresAt":now-chrono::Duration::seconds(1)})).is_err());
    assert!(ensure_review_fresh(&json!({"expiresAt":now+chrono::Duration::minutes(1)})).is_ok());
    assert!(ensure_review_fresh(&json!({})).is_err());
}

#[tokio::test]
#[ignore = "requires owned PERMISSIONS_PHASE03 database and cluster"]
async fn phase09_preview_restore_delegation_audit_and_replay() -> Result<()> {
    let db = fixture::Database::create().await?;
    let result=async {
        let f=fixture::fixture(&db.pool).await?;
        let app:Uuid=sqlx::query_scalar("SELECT id FROM applications WHERE code='system'").fetch_one(&db.pool).await?;
        let permission:Uuid=sqlx::query_scalar("SELECT id FROM application_permissions WHERE application_id=$1 AND code='system:user'").bind(app).fetch_one(&db.pool).await?;
        fixture::native_source(&db.pool,f.members[0],app,json!({"anyOf":[{"allOf":[{"type":"ORGANIZATION_RELATION","relation":"CURRENT_ORG_SUBTREE"}]}]})).await?;
        let member=f.members[0];let path=format!("/api/memberships/{member}/customizations");
        let call=|method,path:String,body,status| {let f=&f;async move{fixture::call(f,&f.root_token,method,&path,body,status).await}};
        let initial=call(Method::GET,path.clone(),Value::Null,StatusCode::OK).await?;
        ensure!(initial["catalog"]["tenant"]["id"]==json!(f.tenant));
        ensure!(initial["catalog"]["organization"]["id"]==json!(f.org));
        ensure!(initial["catalog"]["counts"]==json!({"departments":0,"positions":1,"roles":1}));
        ensure!(initial["catalog"]["applications"][0]["native"]==true);
        ensure!(initial["catalog"]["departments"].as_array().is_some_and(|items|items.iter().all(|d|d["path"].is_string())));
        let request=json!({"expectedVersion":initial["version"],"operationId":Uuid::now_v7(),"reason":"收缩","functionExclusions":[{"applicationId":app,"permissionId":permission}],"dataRestrictions":[{"applicationId":app,"resource":"employee-member","action":"read","disabled":true,"retain":null,"exclude":null}]});
        let preview=call(Method::POST,format!("{path}/preview"),request,StatusCode::OK).await?;
        ensure!(preview["effectiveImpact"]["status"]=="AVAILABLE"&&preview["canSave"]==true);
        let key=permission.to_string();
        ensure!(preview["effectiveImpact"]["before"][0]["functions"][&key]["allowed"]==true);
        ensure!(preview["effectiveImpact"]["after"][0]["functions"][&key]["allowed"]==false);
        ensure!(preview["effectiveImpact"]["before"][0]["resources"]["employee-member"]["read"]["disabled"]==false);
        ensure!(preview["effectiveImpact"]["after"][0]["resources"]["employee-member"]["read"]["disabled"]==true);
        // Preview has not changed stored restrictions.
        ensure!(call(Method::GET,path.clone(),Value::Null,StatusCode::OK).await?["revision"]==0);
        let saved=call(Method::PUT,path.clone(),preview["request"].clone(),StatusCode::OK).await?;
        ensure!(saved["revision"]==1);
        let replay=call(Method::PUT,path.clone(),preview["request"].clone(),StatusCode::OK).await?;
        ensure!(saved==replay);
        let explanation=call(Method::GET,format!("/api/memberships/{member}/effective-authorization"),Value::Null,StatusCode::OK).await?;
        ensure!(explanation["applications"][0]["functions"][&key]["allowed"]==false);
        fixture::call(&f,&f.child_token,Method::GET,&path,Value::Null,StatusCode::FORBIDDEN).await?;
        let restore=json!({"expectedVersion":saved["version"],"operationId":Uuid::now_v7(),"reason":"恢复继承","functionExclusions":[],"dataRestrictions":[]});
        let clear=call(Method::POST,format!("{path}/preview"),restore,StatusCode::OK).await?;
        ensure!(clear["effectiveImpact"]["after"][0]["functions"][&key]["allowed"]==true);
        // Revoking a delegable restored function denies preview even though customization-write remains.
        let root_role:Uuid=sqlx::query_scalar("SELECT r.id FROM roles r JOIN organizations o ON o.id=r.organization_id JOIN tenants t ON t.id=o.tenant_id WHERE t.is_platform AND r.name='root operator'").fetch_one(&db.pool).await?;
        let user_menu:Uuid=sqlx::query_scalar("SELECT id FROM menus WHERE permission='system:user'").fetch_one(&db.pool).await?;
        sqlx::query("DELETE FROM role_menus WHERE role_id=$1 AND menu_id=$2").bind(root_role).bind(user_menu).execute(&db.pool).await?;
        // Even when the target source is dormant, removing its persistent
        // exclusion must not bypass restoration delegation.
        sqlx::query("UPDATE membership_roles SET valid_from=now()+interval '1 hour' WHERE membership_id=$1").bind(member).execute(&db.pool).await?;
        let fresh=call(Method::GET,path.clone(),Value::Null,StatusCode::OK).await?;
        let denied=json!({"expectedVersion":fresh["version"],"operationId":Uuid::now_v7(),"reason":"越权恢复","functionExclusions":[],"dataRestrictions":[]});
        call(Method::POST,format!("{path}/preview"),denied,StatusCode::FORBIDDEN).await?;
        sqlx::query("INSERT INTO role_menus(role_id,menu_id) VALUES($1,$2)").bind(root_role).bind(user_menu).execute(&db.pool).await?;
        sqlx::query("UPDATE membership_roles SET valid_from=now()-interval '1 minute' WHERE membership_id=$1").bind(member).execute(&db.pool).await?;
        let fresh=call(Method::GET,path.clone(),Value::Null,StatusCode::OK).await?;
        let restore=json!({"expectedVersion":fresh["version"],"operationId":Uuid::now_v7(),"reason":"恢复","functionExclusions":[],"dataRestrictions":[]});
        let clear=call(Method::POST,format!("{path}/preview"),restore,StatusCode::OK).await?;
        sqlx::raw_sql("CREATE FUNCTION phase09_audit_fail() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RETURN NULL; END $$; CREATE TRIGGER phase09_audit_fail BEFORE INSERT ON audit_logs FOR EACH ROW WHEN (NEW.action='MEMBERSHIP_CUSTOMIZATION_CHANGE') EXECUTE FUNCTION phase09_audit_fail();").execute(&db.pool).await?;
        call(Method::PUT,path.clone(),clear["request"].clone(),StatusCode::INTERNAL_SERVER_ERROR).await?;
        ensure!(call(Method::GET,path.clone(),Value::Null,StatusCode::OK).await?["revision"]==1);
        sqlx::query("DROP TRIGGER phase09_audit_fail ON audit_logs").execute(&db.pool).await?;
        let restored=call(Method::PUT,path.clone(),clear["request"].clone(),StatusCode::OK).await?;
        ensure!(restored["revision"]==2);
        let mut stale=clear["request"].clone();stale["operationId"]=json!(Uuid::now_v7());
        call(Method::PUT,path,stale,StatusCode::CONFLICT).await?;
        Ok(())
    }.await;
    db.finish(result).await
}
