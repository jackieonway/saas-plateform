use crate::routes::departments::organization_tests::{
    call, get, organization, session, user, Database, SECRET,
};
use crate::{config::Config, routes, util::uuid7::new_uuid};
use anyhow::{ensure, Result};
use axum::http::{Method, StatusCode};
use serde_json::json;
use std::{collections::HashMap, sync::Arc};
use uuid::Uuid;

#[tokio::test]
#[ignore = "creates and removes an owned PostgreSQL database using TEST_DATABASE_URL"]
async fn positions_and_employee_assignments_respect_organization_scope() -> Result<()> {
    let database = Database::create().await?;
    let result = async {
        let pool=&database.pool;
        let tenant: Uuid=sqlx::query_scalar("INSERT INTO tenants(id,name,code,status) VALUES($1,'岗位测试','positions','DISABLED') RETURNING id").bind(new_uuid()).fetch_one(pool).await?;
        let root=organization(pool,tenant,None,"root").await?;
        sqlx::query("UPDATE tenants SET status='ENABLED' WHERE id=$1").bind(tenant).execute(pool).await?;
        let current=organization(pool,tenant,Some(root),"current").await?;
        let child=organization(pool,tenant,Some(current),"child").await?;
        let sibling=organization(pool,tenant,Some(root),"sibling").await?;
        let manager=user(pool,"position-manager",current,true).await?;
        let target=user(pool,"shared-employee",current,false).await?;
        let other=user(pool,"other-employee",current,false).await?;
        sqlx::query("INSERT INTO memberships(id,user_id,organization_id) VALUES($1,$2,$3)").bind(new_uuid()).bind(target).bind(root).execute(pool).await?;
        sqlx::query("UPDATE users SET phone='13800001234' WHERE id=$1").bind(target).execute(pool).await?;
        let app_id: Uuid=sqlx::query_scalar("INSERT INTO applications(id,code,name) VALUES($1,'system','系统管理') RETURNING id").bind(new_uuid()).fetch_one(pool).await?;
        sqlx::query("INSERT INTO tenant_applications(tenant_id,application_id) VALUES($1,$2)").bind(tenant).bind(app_id).execute(pool).await?;
        let role: Uuid=sqlx::query_scalar("INSERT INTO roles(id,tenant_id,organization_id,name) VALUES($1,$2,$3,'岗位管理员') RETURNING id").bind(new_uuid()).bind(tenant).bind(current).fetch_one(pool).await?;
        sqlx::query("INSERT INTO membership_roles(id,membership_id,organization_id,tenant_id,role_id,valid_from) SELECT $1,id,organization_id,$2,$3,now()-interval '1 minute' FROM memberships WHERE user_id=$4 AND organization_id=$5 AND member_type='EMPLOYEE'").bind(new_uuid()).bind(tenant).bind(role).bind(manager).bind(current).execute(pool).await?;
        for org in [root,current,child] { sqlx::query("INSERT INTO organization_applications(organization_id,application_id) VALUES($1,$2)").bind(org).bind(app_id).execute(pool).await?; }
        for permission in ["system:position","system:department","system:user","system:user:write","system:user:membership"] {
            let menu: Uuid=sqlx::query_scalar("INSERT INTO menus(id,application_id,title,permission,type) VALUES($1,$2,$3,$3,'BUTTON') RETURNING id").bind(new_uuid()).bind(app_id).bind(permission).fetch_one(pool).await?;
            sqlx::query("INSERT INTO tenant_menus(tenant_id,menu_id) VALUES($1,$2)").bind(tenant).bind(menu).execute(pool).await?;
            sqlx::query("INSERT INTO role_menus(role_id,menu_id) VALUES($1,$2)").bind(role).bind(menu).execute(pool).await?;
            for org in [root,current,child] { sqlx::query("INSERT INTO organization_menus(organization_id,menu_id) VALUES($1,$2)").bind(org).bind(menu).execute(pool).await?; }
        }
        let mut permissions = pool.begin().await?;
        crate::database::permissions::initialize_in_tx(&mut permissions).await?;
        permissions.commit().await?;
        let config=Config::from_values(&HashMap::from([
            ("DATABASE_URL".into(),"postgres://unused/positions".into()),("JWT_SECRET".into(),SECRET.into()),
            ("APPLICATION_ENVIRONMENT".into(),"development".into()),("MEMBERSHIP_LIFECYCLE_ENABLED".into(),"true".into()),
        ]))?;
        let app=routes::api_router().with_state(crate::sso_test_fixture::state(pool.clone(),Arc::new(config)));
        let token=session(pool,manager,tenant,current).await?;
        let denied=session(pool,other,tenant,current).await?;
        get(&app,&denied,&format!("/api/positions?organizationId={current}"),StatusCode::FORBIDDEN).await?;
        let choices=get(&app,&token,"/api/positions/organizations",StatusCode::OK).await?;
        ensure!(choices[0]["id"]==json!(current)&&!choices.to_string().contains(&root.to_string()),"岗位选择器泄漏上级组织");
        for excluded in [root,sibling,new_uuid()] {
            get(&app,&token,&format!("/api/positions?organizationId={excluded}"),StatusCode::NOT_FOUND).await?;
            get(&app,&token,&format!("/api/positions?organizationId={excluded}&purpose=member-assignment"),StatusCode::NOT_FOUND).await?;
            get(&app,&token,&format!("/api/departments/tree?organizationId={excluded}&purpose=member-assignment"),StatusCode::NOT_FOUND).await?;
            call(&app,&token,Method::POST,"/api/positions",Some(json!({"organizationId":excluded,"name":"越界岗位","code":"invalid"})),StatusCode::NOT_FOUND).await?;
        }
        let parent_position=new_uuid();
        sqlx::query("INSERT INTO positions(id,organization_id,name,code) VALUES($1,$2,'上级岗位','parent')").bind(parent_position).bind(root).execute(pool).await?;
        call(&app,&token,Method::DELETE,&format!("/api/positions/{parent_position}"),None,StatusCode::NOT_FOUND).await?;
        let mut body=json!({"organizationId":current,"name":"营业员","code":"staff","description":"门店营业岗位","sortOrder":2,"status":"ENABLED"});
        let position=call(&app,&token,Method::POST,"/api/positions",Some(body.clone()),StatusCode::OK).await?;
        let id=position["id"].as_str().unwrap();
        call(&app,&token,Method::POST,"/api/positions",Some(body.clone()),StatusCode::CONFLICT).await?;
        call(&app,&token,Method::POST,"/api/positions",Some(json!({"organizationId":child,"name":"下级岗位","code":"child"})),StatusCode::OK).await?;
        let membership_path=format!("/api/users/{target}/memberships");
        get(&app,&token,&membership_path,StatusCode::NOT_FOUND).await?;
        call(&app,&token,Method::PUT,&membership_path,Some(json!({"items":[]})),StatusCode::NOT_FOUND).await?;
        let membership:Uuid=sqlx::query_scalar("SELECT id FROM memberships WHERE user_id=$1 AND organization_id=$2 AND member_type='EMPLOYEE'").bind(target).bind(current).fetch_one(pool).await?;
        let assignment=new_uuid();
        sqlx::query("INSERT INTO membership_position_assignments(id,membership_id,organization_id,position_id,valid_from) VALUES($1,$2,$3,$4,now()-interval '1 minute')").bind(assignment).bind(membership).bind(current).bind(uuid::Uuid::parse_str(id)?).execute(pool).await?;
        let listed=get(&app,&token,&format!("/api/positions?organizationId={current}"),StatusCode::OK).await?;
        ensure!(listed[0]["memberCount"]==1,"规范岗位关系未计入岗位人数");
        call(&app,&token,Method::DELETE,&format!("/api/positions/{id}"),None,StatusCode::CONFLICT).await?;
        body["status"]=json!("DISABLED");
        call(&app,&token,Method::PUT,&format!("/api/positions/{id}"),Some(body.clone()),StatusCode::OK).await?;
        let options=get(&app,&token,&format!("/api/positions?organizationId={current}&purpose=member-assignment"),StatusCode::OK).await?;
        ensure!(options==json!([]),"停用岗位仍可用于新分配");
        body["name"]=json!("资深营业员");
        call(&app,&token,Method::PUT,&format!("/api/positions/{id}"),Some(body.clone()),StatusCode::OK).await?;
        let updated=get(&app,&token,&format!("/api/positions?organizationId={current}"),StatusCode::OK).await?;
        ensure!(updated[0]["name"]=="资深营业员"&&updated[0]["memberCount"]==1,"岗位改名破坏规范岗位关系");
        sqlx::raw_sql("CREATE FUNCTION reject_position_audit() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'position audit rejected'; END $$; CREATE TRIGGER reject_position_audit BEFORE INSERT ON audit_logs FOR EACH ROW WHEN (NEW.action='UPDATE_POSITION') EXECUTE FUNCTION reject_position_audit();").execute(pool).await?;
        body["name"]=json!("不应提交");
        call(&app,&token,Method::PUT,&format!("/api/positions/{id}"),Some(body.clone()),StatusCode::INTERNAL_SERVER_ERROR).await?;
        let name:String=sqlx::query_scalar("SELECT name FROM positions WHERE id=$1").bind(uuid::Uuid::parse_str(id)?).fetch_one(pool).await?;
        ensure!(name=="资深营业员","审计失败未回滚岗位变更");
        sqlx::query("DROP TRIGGER reject_position_audit ON audit_logs").execute(pool).await?;
        sqlx::query("DELETE FROM membership_position_assignments WHERE id=$1").bind(assignment).execute(pool).await?;
        call(&app,&token,Method::DELETE,&format!("/api/positions/{id}"),None,StatusCode::OK).await?;
        let deleted:bool=sqlx::query_scalar("SELECT NOT EXISTS(SELECT 1 FROM positions WHERE id=$1)").bind(Uuid::parse_str(id)?).fetch_one(pool).await?;
        ensure!(deleted,"岗位删除未生效");
        Ok(())
    }.await;
    database.finish(result).await
}
