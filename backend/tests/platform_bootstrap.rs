use anyhow::{ensure, Context, Result};
use argon2::{
    password_hash::{PasswordHash, PasswordVerifier},
    Argon2,
};
use saas_platform_backend::database::{
    bootstrap::initialize_platform,
    interface_catalog::{synchronize_native, NATIVE_API_DECLARATIONS},
    menu_catalog::{synchronize_system_menus, MenuCatalogResult},
    run_migrations,
};
use sqlx::{
    postgres::{PgConnectOptions, PgPoolOptions},
    Connection, PgConnection,
};
use std::str::FromStr;
use uuid::Uuid;

#[tokio::test]
#[ignore = "使用 TEST_DATABASE_URL 创建并删除专属 PostgreSQL 测试库"]
async fn platform_bootstrap_is_atomic_complete_and_idempotent() -> Result<()> {
    let options = PgConnectOptions::from_str(&std::env::var("TEST_DATABASE_URL")?)?;
    let mut admin = PgConnection::connect_with(&options.clone().database("postgres")).await?;
    let name = format!("platform_bootstrap_test_{}", Uuid::now_v7().simple());
    sqlx::query(&format!("CREATE DATABASE \"{name}\""))
        .execute(&mut admin)
        .await?;
    let result: Result<()> = async {
        let pool = PgPoolOptions::new().max_connections(4).connect_with(options.database(&name)).await?;
        let result: Result<()> = async {
            run_migrations(&pool).await?;
            ensure!(initialize_platform(&pool,"admin","admin123").await.is_err(),"弱密码未被拒绝");
            sqlx::raw_sql("CREATE FUNCTION reject_bootstrap_member() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'fixture rejection'; END $$; \
                CREATE TRIGGER reject_bootstrap_member BEFORE INSERT ON memberships FOR EACH ROW EXECUTE FUNCTION reject_bootstrap_member();")
                .execute(&pool).await?;
            ensure!(initialize_platform(&pool,"admin","Owned-Initial-Password9!").await.is_err(),"部分初始化未失败");
            let count: i64 = sqlx::query_scalar("SELECT (SELECT count(*) FROM tenants)+(SELECT count(*) FROM organizations)+(SELECT count(*) FROM users)")
                .fetch_one(&pool).await?;
            ensure!(count==0,"初始化失败留下部分数据");
            sqlx::query("DROP TRIGGER reject_bootstrap_member ON memberships").execute(&pool).await?;

            sqlx::raw_sql("CREATE FUNCTION reject_bootstrap_regions() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'fixture region import rejection'; END $$; CREATE TRIGGER reject_bootstrap_regions BEFORE INSERT ON regions FOR EACH ROW EXECUTE FUNCTION reject_bootstrap_regions();")
                .execute(&pool).await?;
            ensure!(initialize_platform(&pool,"admin","Owned-Initial-Password9!").await.is_err(),"地区导入失败未使初始化失败");
            let partial:i64=sqlx::query_scalar("SELECT (SELECT count(*) FROM users)+(SELECT count(*) FROM tenants)+(SELECT count(*) FROM organizations)+(SELECT count(*) FROM region_versions)+(SELECT count(*) FROM regions)")
                .fetch_one(&pool).await?;
            ensure!(partial==0,"地区导入失败留下部分初始化数据");
            sqlx::query("DROP TRIGGER reject_bootstrap_regions ON regions").execute(&pool).await?;

            let (first,parallel) = tokio::join!(
                initialize_platform(&pool,"admin","Owned-Initial-Password9!"),
                initialize_platform(&pool,"admin","Owned-Initial-Password9!")
            );
            let first=first?;let parallel=parallel?;
            let catalog:(bool,i64,i64)=sqlx::query_as("SELECT v.imported,count(r.source_id),count(DISTINCT r.level) FROM region_versions v JOIN regions r ON r.version=v.version WHERE v.version='2023' GROUP BY v.imported")
                .fetch_one(&pool).await?;
            ensure!(catalog==(true,665_923,6),"默认行政区划版本、记录数或层级不完整: {catalog:?}");
            sqlx::query("UPDATE regions SET name='自定义地区验证' WHERE version='2023' AND source_id=(SELECT min(source_id) FROM regions WHERE version='2023')").execute(&pool).await?;
            ensure!(first.created != parallel.created,"并发初始化未序列化");
            ensure!(first.admin_id==parallel.admin_id && first.tenant_id==parallel.tenant_id && first.organization_id==parallel.organization_id,"并发初始化产生不同实体");
            let row:(i64,i64,i64,i64)=sqlx::query_as("SELECT \
                (SELECT count(*) FROM tenants WHERE is_platform), \
                (SELECT count(*) FROM organizations WHERE parent_id IS NULL), \
                (SELECT count(*) FROM users WHERE is_super_admin AND status='ENABLED'), \
                (SELECT count(*) FROM memberships WHERE member_type='EMPLOYEE' AND status='ENABLED')")
                .fetch_one(&pool).await?;
            ensure!(row==(1,1,1,1),"平台租户、根组织、超管或成员关系不完整");
            let hash:String=sqlx::query_scalar("SELECT password_hash FROM users WHERE id=$1").bind(first.admin_id).fetch_one(&pool).await?;
            ensure!(Argon2::default().verify_password(b"Owned-Initial-Password9!",&PasswordHash::new(&hash).map_err(|_|anyhow::anyhow!("密码摘要无效"))?).is_ok(),"超管密码无法验证");
            let invalid_ids:i64=sqlx::query_scalar("SELECT count(*) FROM (SELECT id FROM tenants UNION ALL SELECT id FROM organizations UNION ALL SELECT id FROM users UNION ALL SELECT id FROM memberships UNION ALL SELECT id FROM roles UNION ALL SELECT id FROM applications UNION ALL SELECT id FROM menus) records WHERE NOT is_uuid_v7(id)")
                .fetch_one(&pool).await?;
            ensure!(invalid_ids==0,"初始化未使用 UUIDv7");
            let grants:(i64,i64,i64,i64,i64)=sqlx::query_as("SELECT (SELECT count(*) FROM menus), (SELECT count(*) FROM role_menus), (SELECT count(*) FROM tenant_menus), (SELECT count(*) FROM organization_menus), (SELECT count(*) FROM membership_roles)")
                .fetch_one(&pool).await?;
            ensure!(grants.0>=32 && grants.0==grants.1 && grants.0==grants.2 && grants.0==grants.3 && grants.4==1,"菜单和角色授权不完整");
            let retired:i64=sqlx::query_scalar("SELECT count(*) FROM menus WHERE permission IN ('system:deployment:read','system:deployment:write','system:distribution:read','system:distribution:write')")
                .fetch_one(&pool).await?;
            ensure!(retired==0,"初始化仍登记已撤下的部署和分发按钮");
            let member_permissions: Vec<(String,String)> = sqlx::query_as(
                "SELECT path,permission FROM menus WHERE path IN ('/system/users','/system/customers') ORDER BY path",
            ).fetch_all(&pool).await?;
            ensure!(member_permissions==vec![
                ("/system/customers".into(),"system:customer".into()),
                ("/system/users".into(),"system:user".into()),
            ],"员工和客户读取权限未分离");
            for permission in ["system:user:write","system:customer:write","system:role:assign","system:account:write","system:account:reset-password"] {
                let granted:bool=sqlx::query_scalar("SELECT count(*)=1 FROM menus m JOIN role_menus rm ON rm.menu_id=m.id JOIN roles r ON r.id=rm.role_id JOIN tenant_menus tm ON tm.menu_id=m.id AND tm.tenant_id=r.tenant_id JOIN organization_menus om ON om.menu_id=m.id AND om.organization_id=r.organization_id WHERE m.permission=$1 AND m.type='BUTTON' AND r.code='super_admin' AND r.organization_id=$2")
                    .bind(permission).bind(first.organization_id).fetch_one(&pool).await?;
                ensure!(granted,"独立成员、委派或账号动作未初始化: {permission}");
            }
            for (path,permission,parent) in [
                ("/system/regions","system:region","平台配置"),
                ("/system/sessions","system:session","开放平台"),
                ("/system/data-policies","system:data-policy:read","组织机构"),
            ] {
                let complete:bool=sqlx::query_scalar("SELECT count(*)=1 FROM menus m JOIN menus p ON p.id=m.parent_id WHERE m.path=$1 AND m.permission=$2 AND p.title=$3 AND m.type='MENU' AND m.visible AND m.status='ENABLED' AND EXISTS(SELECT 1 FROM tenant_menus WHERE tenant_id=$4 AND menu_id=m.id) AND EXISTS(SELECT 1 FROM organization_menus WHERE organization_id=$5 AND menu_id=m.id) AND EXISTS(SELECT 1 FROM role_menus rm JOIN roles r ON r.id=rm.role_id WHERE r.code='super_admin' AND r.organization_id=$5 AND rm.menu_id=m.id)")
                    .bind(path).bind(permission).bind(parent).bind(first.tenant_id).bind(first.organization_id).fetch_one(&pool).await?;
                ensure!(complete,"内置入口及租户、组织、角色授权不完整: {path}");
            }
            let revoke_granted:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM menus m JOIN role_menus rm ON rm.menu_id=m.id JOIN roles r ON r.id=rm.role_id JOIN tenant_menus tm ON tm.menu_id=m.id AND tm.tenant_id=r.tenant_id JOIN organization_menus om ON om.menu_id=m.id AND om.organization_id=r.organization_id WHERE m.permission='system:session:revoke' AND r.code='super_admin' AND r.organization_id=$1)")
                .bind(first.organization_id).fetch_one(&pool).await?;
            ensure!(revoke_granted,"会话吊销按钮未完整授权");
            let auth_private_rows:i64=sqlx::query_scalar("SELECT (SELECT count(*) FROM auth_clients)+(SELECT count(*) FROM platform_sessions)+(SELECT count(*) FROM bff_sessions)")
                .fetch_one(&pool).await?;
            ensure!(auth_private_rows==0,"初始化意外创建客户端或登录会话");
            let again=initialize_platform(&pool,"admin","Different-Initial-Password9!").await?;
            ensure!(!again.created && again.admin_id==first.admin_id,"重复初始化未保留账号");
            let retained:String=sqlx::query_scalar("SELECT password_hash FROM users WHERE id=$1").bind(first.admin_id).fetch_one(&pool).await?;
            ensure!(hash==retained,"重复执行重置了密码");
            let retained_catalog:(i64,i64)=sqlx::query_as("SELECT count(*),count(*) FILTER(WHERE name='自定义地区验证') FROM regions WHERE version='2023'").fetch_one(&pool).await?;
            ensure!(retained_catalog==(665_923,1),"重复初始化重导、重复或覆盖了已导入地区数据");
            ensure!(initialize_platform(&pool,"another-admin","Owned-Initial-Password9!").await.is_err(),"已有数据被接管");
            ensure!(synchronize_system_menus(&pool).await?==MenuCatalogResult::default(),"完整的新安装不应产生目录修复");

            // 复现截图里的存量目录：客户复用员工读取权限，缺少独立维护按钮，并残留部署按钮。
            let system:Uuid=sqlx::query_scalar("SELECT id FROM applications WHERE code='system'").fetch_one(&pool).await?;

            // 启动同步完整登记平台路由；重复执行不产生额外写入。
            let declared=NATIVE_API_DECLARATIONS.len() as i64;
            let first_sync=synchronize_native(&pool).await?;
            ensure!(first_sync.declared==NATIVE_API_DECLARATIONS.len(),"原生接口同步数量与声明不一致");
            let native_counts:(i64,i64)=sqlx::query_as(
                "SELECT (SELECT count(*) FROM api_operations WHERE application_id=$1), \
                        (SELECT count(*) FROM api_endpoints WHERE application_id=$1 AND source='NATIVE')",
            ).bind(system).fetch_one(&pool).await?;
            ensure!(native_counts==(declared,declared),"原生接口未完整登记: {native_counts:?}");
            let native_snapshot:(i64,String)=sqlx::query_as(
                "SELECT count(*),COALESCE(MAX(updated_at)::text,'') FROM api_operations WHERE application_id=$1",
            ).bind(system).fetch_one(&pool).await?;
            ensure!(synchronize_native(&pool).await?.declared==NATIVE_API_DECLARATIONS.len(),"原生接口重复同步数量不一致");
            let repeated_snapshot:(i64,String)=sqlx::query_as(
                "SELECT count(*),COALESCE(MAX(updated_at)::text,'') FROM api_operations WHERE application_id=$1",
            ).bind(system).fetch_one(&pool).await?;
            ensure!(native_snapshot==repeated_snapshot,"原生接口重复同步产生了写入");

            let manual_endpoint=Uuid::now_v7();
            let manual_operation=Uuid::now_v7();
            let manual_route=format!("/api/test-manual-{}",Uuid::now_v7().simple());
            sqlx::query("INSERT INTO api_endpoints(id,application_id,method,route_template,source,contract_digest) VALUES($1,$2,'GET',$3,'MANUAL',repeat('a',64))")
                .bind(manual_endpoint).bind(system).bind(&manual_route).execute(&pool).await?;
            sqlx::query("INSERT INTO api_operations(id,application_id,endpoint_id,operation_code,variant_key,name) VALUES($1,$2,$3,'test_manual_preserved','default','手工接口')")
                .bind(manual_operation).bind(system).bind(manual_endpoint).execute(&pool).await?;
            let stale_endpoint=Uuid::now_v7();
            let stale_operation=Uuid::now_v7();
            let stale_route=format!("/api/test-stale-{}",Uuid::now_v7().simple());
            sqlx::query("INSERT INTO api_endpoints(id,application_id,method,route_template,source,contract_digest) VALUES($1,$2,'GET',$3,'NATIVE',repeat('b',64))")
                .bind(stale_endpoint).bind(system).bind(&stale_route).execute(&pool).await?;
            sqlx::query("INSERT INTO api_operations(id,application_id,endpoint_id,operation_code,variant_key,name) VALUES($1,$2,$3,'native-test-stale','default','失效原生接口')")
                .bind(stale_operation).bind(system).bind(stale_endpoint).execute(&pool).await?;
            sqlx::query("INSERT INTO api_operations(id,application_id,endpoint_id,operation_code,variant_key,name) SELECT $1,$2,e.id,'native-test-stale-on-endpoint','stale','同端点失效操作' FROM api_endpoints e WHERE e.application_id=$2 AND e.method='GET' AND e.route_template='/api/applications'")
                .bind(Uuid::now_v7()).bind(system).execute(&pool).await?;
            synchronize_native(&pool).await?;
            let after_sync:(i64,i64,i64,i64)=sqlx::query_as(
                "SELECT (SELECT count(*) FROM api_operations WHERE id=$1), \
                        (SELECT count(*) FROM api_endpoints WHERE id=$2), \
                        (SELECT count(*) FROM api_operations WHERE application_id=$3 AND operation_code='native-test-stale-on-endpoint'), \
                        (SELECT count(*) FROM api_operations WHERE application_id=$3)",
            ).bind(manual_operation).bind(stale_endpoint).bind(system).fetch_one(&pool).await?;
            ensure!(after_sync==(1,0,0,declared+1),"失效原生操作未按声明清理或误删手工接口: {after_sync:?}");
            let manual_source:String=sqlx::query_scalar("SELECT source FROM api_endpoints WHERE id=$1")
                .bind(manual_endpoint).fetch_one(&pool).await?;
            ensure!(manual_source=="MANUAL","同步覆盖了手工端点来源");

            let employee:Uuid=sqlx::query_scalar("SELECT id FROM menus WHERE path='/system/users'").fetch_one(&pool).await?;
            let customer:Uuid=sqlx::query_scalar("SELECT id FROM menus WHERE path='/system/customers'").fetch_one(&pool).await?;
            sqlx::query("UPDATE menus SET type='BUTTON' WHERE id=$1").bind(customer).execute(&pool).await?;
            ensure!(synchronize_system_menus(&pool).await.is_err(),"目录类型错误仍被报告为同步成功");
            sqlx::query("UPDATE menus SET type='MENU' WHERE id=$1").bind(customer).execute(&pool).await?;
            let ordinary_role=Uuid::now_v7();
            sqlx::query("INSERT INTO roles(id,tenant_id,organization_id,name,code) VALUES($1,$2,$3,'普通只读角色','catalog_reader')")
                .bind(ordinary_role).bind(first.tenant_id).bind(first.organization_id).execute(&pool).await?;
            sqlx::query("INSERT INTO role_menus(role_id,menu_id) VALUES($1,$2),($1,$3)")
                .bind(ordinary_role).bind(employee).bind(customer).execute(&pool).await?;
            sqlx::query("UPDATE menus SET title='用户管理' WHERE id=$1").bind(employee).execute(&pool).await?;
            sqlx::query("UPDATE menus SET permission='system:user' WHERE id=$1").bind(customer).execute(&pool).await?;
            sqlx::query("DELETE FROM menus WHERE permission IN ('system:user:write','system:customer:write','system:role:assign','system:account:write','system:account:reset-password')")
                .execute(&pool).await?;
            for permission in ["system:deployment:read","system:deployment:write","system:distribution:read","system:distribution:write"] {
                sqlx::query("INSERT INTO menus(id,application_id,type,title,permission,visible) VALUES($1,$2,'BUTTON','已撤下按钮',$3,false)")
                    .bind(Uuid::now_v7()).bind(system).bind(permission).execute(&pool).await?;
            }
            let custom_directory=Uuid::now_v7();
            sqlx::query("INSERT INTO menus(id,application_id,type,title,sort_order) VALUES($1,$2,'DIR','自定义人员目录',17)")
                .bind(custom_directory).bind(system).execute(&pool).await?;
            sqlx::query("INSERT INTO tenant_menus(tenant_id,menu_id) VALUES($1,$2)")
                .bind(first.tenant_id).bind(custom_directory).execute(&pool).await?;
            sqlx::query("INSERT INTO organization_menus(organization_id,menu_id) VALUES($1,$2)")
                .bind(first.organization_id).bind(custom_directory).execute(&pool).await?;
            sqlx::query("INSERT INTO role_menus(role_id,menu_id) SELECT id,$1 FROM roles WHERE organization_id=$2 AND code='super_admin'")
                .bind(custom_directory).bind(first.organization_id).execute(&pool).await?;
            sqlx::query("UPDATE menus SET parent_id=$2,sort_order=123,visible=false WHERE id=$1")
                .bind(employee).bind(custom_directory).execute(&pool).await?;

            // 在旧按钮已删除、员工动作已创建后故意失败，全部目录变更必须回滚。
            sqlx::raw_sql("CREATE FUNCTION reject_catalog_customer() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'catalog fixture rejection'; END $$; \
                CREATE TRIGGER reject_catalog_customer BEFORE UPDATE ON menus FOR EACH ROW WHEN (OLD.path='/system/customers') EXECUTE FUNCTION reject_catalog_customer();")
                .execute(&pool).await?;
            ensure!(synchronize_system_menus(&pool).await.is_err(),"目录中途写入失败未向调用方报告");
            let rollback:(i64,i64,String,String)=sqlx::query_as("SELECT \
                (SELECT count(*) FROM menus WHERE permission IN ('system:deployment:read','system:deployment:write','system:distribution:read','system:distribution:write')), \
                (SELECT count(*) FROM menus WHERE permission IN ('system:user:write','system:role:assign','system:account:write','system:account:reset-password')), \
                (SELECT title FROM menus WHERE id=$1),(SELECT permission FROM menus WHERE id=$2)")
                .bind(employee).bind(customer).fetch_one(&pool).await?;
            ensure!(rollback==(4,0,"用户管理".into(),"system:user".into()),"目录修复失败留下部分写入: {rollback:?}");
            sqlx::query("DROP TRIGGER reject_catalog_customer ON menus").execute(&pool).await?;
            let repaired=synchronize_system_menus(&pool).await?;
            ensure!(repaired.created_menus==5 && repaired.updated_menus==2 && repaired.removed_menus==4 && repaired.added_grants==15,
                "目录修复范围错误: {repaired:?}");
            let customization:(Uuid,i32,bool)=sqlx::query_as("SELECT parent_id,sort_order,visible FROM menus WHERE id=$1")
                .bind(employee).fetch_one(&pool).await?;
            ensure!(customization==(custom_directory,123,false),"内置目录修复覆盖了自定义父级、排序或可见性");
            let reader_permissions:Vec<String>=sqlx::query_scalar("SELECT m.permission FROM role_menus rm JOIN menus m ON m.id=rm.menu_id WHERE rm.role_id=$1 ORDER BY m.permission")
                .bind(ordinary_role).fetch_all(&pool).await?;
            ensure!(reader_permissions==["system:customer","system:user"],"只读角色被增授写权限或丢失既有客户读取权限");
            ensure!(synchronize_system_menus(&pool).await?==MenuCatalogResult::default(),"目录修复重复执行产生额外写入");
            // 缺失入口也能重新登记；不会给已有普通角色自动授予新建菜单。
            sqlx::query("DELETE FROM menus WHERE id=$1").bind(customer).execute(&pool).await?;
            let restored=synchronize_system_menus(&pool).await?;
            ensure!(restored.created_menus==2 && restored.added_grants==6,"未恢复缺失的客户入口和维护按钮");
            let restored_customer:Uuid=sqlx::query_scalar("SELECT id FROM menus WHERE path='/system/customers'").fetch_one(&pool).await?;
            let broadened:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM role_menus WHERE role_id=$1 AND menu_id=$2)")
                .bind(ordinary_role).bind(restored_customer).fetch_one(&pool).await?;
            ensure!(!broadened,"普通角色被自动授予新创建的客户目录");
            Ok(())
        }.await;
        pool.close().await;
        result
    }.await;
    let cleanup = sqlx::query(&format!("DROP DATABASE \"{name}\" WITH (FORCE)"))
        .execute(&mut admin)
        .await
        .context("测试库清理失败");
    cleanup?;
    println!("专属初始化测试库已清理");
    result
}
