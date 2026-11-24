//! Real database regressions for the canonical permission cutover.
use anyhow::{ensure, Result};
use chrono::Utc;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    extractors::CurrentUser,
    membership_relation_management::tests::{fixture, native_source, Database},
    notifications::{PublishBody, Publisher},
    state::AppState,
};

async fn actor(pool: &PgPool, user: Uuid, tenant: Uuid, org: Uuid) -> Result<CurrentUser> {
    let session_id = crate::sso_test_fixture::session(pool, user, tenant, org).await?;
    let (username, is_super_admin): (String, bool) =
        sqlx::query_as("SELECT username,is_super_admin FROM users WHERE id=$1")
            .bind(user)
            .fetch_one(pool)
            .await?;
    Ok(CurrentUser {
        user_id: user,
        username,
        real_name: String::new(),
        is_super_admin,
        tenant_id: tenant,
        org_id: org,
        session_id,
    })
}

async fn system_function(pool: &PgPool, code: &str, role: Uuid) -> Result<(Uuid, Uuid)> {
    let mut tx = pool.begin().await?;
    let app: Uuid = sqlx::query_scalar("SELECT id FROM applications WHERE code='system'")
        .fetch_one(&mut *tx)
        .await?;
    let menu = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO menus(id,application_id,type,title,permission) VALUES($1,$2,'BUTTON',$3,$3)",
    )
    .bind(menu)
    .bind(app)
    .bind(code)
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO tenant_menus(tenant_id,menu_id) SELECT id,$1 FROM tenants")
        .bind(menu)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO organization_menus(organization_id,menu_id) SELECT id,$1 FROM organizations",
    )
    .bind(menu)
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO role_menus(role_id,menu_id) VALUES($1,$2)")
        .bind(role)
        .bind(menu)
        .execute(&mut *tx)
        .await?;
    crate::database::permissions::initialize_in_tx(&mut tx).await?;
    let permission = sqlx::query_scalar(
        "SELECT id FROM application_permissions WHERE application_id=$1 AND code=$2",
    )
    .bind(app)
    .bind(code)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((app, permission))
}

#[tokio::test]
#[ignore = "requires the explicit task-owned permissions cluster"]
async fn canonical_sources_administrator_creation_and_silent_insert_failure() -> Result<()> {
    let db = Database::create().await?;
    let result=async {
        let f=fixture(&db.pool).await?;
        let role=f.roles[0];
        sqlx::query("UPDATE roles SET code='org_admin',built_in=true WHERE id=$1").bind(role).execute(&db.pool).await?;
        sqlx::query("INSERT INTO role_menus(role_id,menu_id) SELECT $1,id FROM menus WHERE permission='system:user'").bind(role).execute(&db.pool).await?;
        for _ in 0..2 {
            let mut tx=db.pool.begin().await?;
            super::onboarding::attach_contact_administrator(&mut tx,&f.state.config,f.tenant,f.org,"org_admin",super::onboarding::ContactAccount {user_id:f.users[0],username:"p03-a".into(),created:false,initial_password:None}).await?;
            tx.commit().await?;
        }
        let count:i64=sqlx::query_scalar("SELECT count(*) FROM membership_roles WHERE membership_id=$1 AND role_id=$2").bind(f.members[0]).bind(role).fetch_one(&db.pool).await?;
        ensure!(count==1,"administrator initialization must be canonical and idempotent");
        let a=actor(&db.pool,f.users[0],f.tenant,f.org).await?;
        let permissions=crate::authorization::permissions_of(&crate::authorization::context_menu_rows(&f.state,&a,None).await?);
        ensure!(permissions.contains("system:user"),"new administrator has no effective role source");
        let mut tx=db.pool.begin().await?;
        ensure!(super::onboarding::existing_administrator(&mut tx,f.org,"org_admin").await?.is_some());
        tx.rollback().await?;
        sqlx::raw_sql("CREATE FUNCTION owned_skip_member_role() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RETURN NULL; END $$; CREATE TRIGGER owned_skip_member_role BEFORE INSERT ON membership_roles FOR EACH ROW EXECUTE FUNCTION owned_skip_member_role();").execute(&db.pool).await?;
        let mut tx=db.pool.begin().await?;
        ensure!(super::onboarding::attach_contact_administrator(&mut tx,&f.state.config,f.tenant,f.org,"org_admin",super::onboarding::ContactAccount {user_id:f.users[1],username:"p03-b".into(),created:false,initial_password:None}).await.is_err(),"a skipped canonical INSERT was reported as success");
        tx.rollback().await?;
        let absent:bool=sqlx::query_scalar("SELECT to_regclass('public.user_roles') IS NULL AND to_regclass('public.membership_data_grants') IS NULL").fetch_one(&db.pool).await?;
        ensure!(absent,"fresh baseline must not contain retired permission tables");
        Ok(())
    }.await;
    db.finish(result).await
}

#[tokio::test]
#[ignore = "requires the explicit task-owned permissions cluster"]
async fn canonical_sources_application_recheck_exclusions_expiry_and_member_counts() -> Result<()> {
    let db = Database::create().await?;
    let result=async {
        let f=fixture(&db.pool).await?;
        let (user,tenant,org,root_role):(Uuid,Uuid,Uuid,Uuid)=sqlx::query_as("SELECT m.user_id,o.tenant_id,o.id,mr.role_id FROM memberships m JOIN organizations o ON o.id=m.organization_id JOIN tenants t ON t.id=o.tenant_id AND t.is_platform JOIN membership_roles mr ON mr.membership_id=m.id").fetch_one(&db.pool).await?;
        let (app,_)=system_function(&db.pool,"system:application",root_role).await?;
        system_function(&db.pool,"system:tenant",root_role).await?;
        system_function(&db.pool,"system:authorization",root_role).await?;
        sqlx::query("UPDATE users SET is_super_admin=false WHERE id=$1").bind(user).execute(&db.pool).await?;
        let a=actor(&db.pool,user,tenant,org).await?;
        let mut tx=db.pool.begin().await?;
        ensure!(super::application_setup::actor_permissions(&mut tx,&a).await?.contains("system:authorization"));
        tx.rollback().await?;
        let allowed_before:bool=sqlx::query_scalar("SELECT platform_member_function_allowed($1,'system:role')").bind(a.session_id).fetch_one(&db.pool).await?;
        ensure!(allowed_before,"SQL control-plane proof did not accept a valid canonical role");
        let member:Uuid=sqlx::query_scalar("SELECT membership_id FROM platform_sessions WHERE id=$1").bind(a.session_id).fetch_one(&db.pool).await?;
        let permission:Uuid=sqlx::query_scalar("SELECT id FROM application_permissions WHERE application_id=$1 AND code='system:role'").bind(app).fetch_one(&db.pool).await?;
        sqlx::query("INSERT INTO membership_customizations(membership_id,organization_id) VALUES($1,$2)").bind(member).bind(org).execute(&db.pool).await?;
        sqlx::query("INSERT INTO membership_function_exclusions VALUES($1,$2,$3)").bind(member).bind(app).bind(permission).execute(&db.pool).await?;
        sqlx::query("UPDATE users SET is_super_admin=true WHERE id=$1").bind(user).execute(&db.pool).await?;
        let mut tx=db.pool.begin().await?;
        ensure!(!super::application_setup::actor_permissions(&mut tx,&a).await?.contains("system:role"),"super-admin bypassed the member exclusion");
        tx.rollback().await?;
        let allowed:bool=sqlx::query_scalar("SELECT platform_member_function_allowed($1,'system:role')").bind(a.session_id).fetch_one(&db.pool).await?;
        ensure!(!allowed,"SQL control-plane proof ignored personal exclusion");
        let dependent:bool=sqlx::query_scalar("SELECT platform_member_function_allowed($1,'system:role:assign')").bind(a.session_id).fetch_one(&db.pool).await?;
        ensure!(!dependent,"SQL control-plane proof ignored an excluded prerequisite");
        sqlx::query("INSERT INTO membership_roles(id,membership_id,organization_id,tenant_id,role_id,valid_from) VALUES($1,$2,$3,$4,$5,now()-interval '1 minute'),($6,$7,$8,$4,$5,now()-interval '1 minute'),($9,$10,$3,$4,$5,now()+interval '1 day')")
            .bind(Uuid::now_v7()).bind(f.members[0]).bind(f.org).bind(f.tenant).bind(f.roles[0])
            .bind(Uuid::now_v7()).bind(f.members[2]).bind(f.child)
            .bind(Uuid::now_v7()).bind(f.members[1]).execute(&db.pool).await?;
        let count=super::users::active_role_member_count_sql("$1","$2");
        let all:i64=sqlx::query_scalar(&format!("SELECT {count}")).bind(f.roles[0]).bind(None::<Vec<Uuid>>).fetch_one(&db.pool).await?;
        let scoped:i64=sqlx::query_scalar(&format!("SELECT {count}")).bind(f.roles[0]).bind(vec![f.child]).fetch_one(&db.pool).await?;
        ensure!(all==2 && scoped==1,"counts must use active member identities, including child assignments");
        sqlx::query("UPDATE membership_roles SET valid_until=now() WHERE membership_id=$1").bind(member).execute(&db.pool).await?;
        let mut tx=db.pool.begin().await?;
        ensure!(super::application_setup::actor_permissions(&mut tx,&a).await.is_err(),"expired roles still passed the transaction recheck");
        tx.rollback().await?;
        Ok(())
    }.await;
    db.finish(result).await
}

fn notice(key: &str, user: Uuid, org: Uuid) -> Result<PublishBody> {
    Ok(serde_json::from_value(
        json!({"idempotencyKey":key,"target":{"kind":"USER","userId":user,"organizationId":org},"type":"INFO","title":"权限回归","content":"","link":""}),
    )?)
}

async fn publish(
    state: &AppState,
    a: &CurrentUser,
    app: Uuid,
    body: PublishBody,
) -> Result<crate::notifications::Publication, crate::error::AppError> {
    crate::notifications::publish(
        state,
        Publisher {
            user_id: a.user_id,
            tenant_id: a.tenant_id,
            organization_id: a.org_id,
            application_id: app,
            session_id: a.session_id,
            token_hash: None,
            token_expires_at: Some(Utc::now() + chrono::Duration::minutes(5)),
        },
        body,
        "127.0.0.1",
        "owned-permission-regression",
    )
    .await
}

#[tokio::test]
#[ignore = "requires the explicit task-owned permissions cluster"]
async fn canonical_sources_notification_policy_revocation_and_persistent_restrictions() -> Result<()>
{
    let db = Database::create().await?;
    let result=async {
        let f=fixture(&db.pool).await?;
        let app:Uuid=sqlx::query_scalar("SELECT id FROM applications WHERE code='system'").fetch_one(&db.pool).await?;
        let allow=json!({"anyOf":[{"allOf":[{"type":"ORGANIZATION_RELATION","relation":"CURRENT_ORG_SUBTREE"}]}]});
        let (role,_)=native_source(&db.pool,f.members[0],app,allow.clone()).await?;
        let (_,permission)=system_function(&db.pool,"notification:publish",role).await?;
        let a=actor(&db.pool,f.users[0],f.tenant,f.org).await?;
        ensure!(publish(&f.state,&a,app,notice("no-source",f.users[1],f.org)?).await.is_err());
        let policy=Uuid::now_v7();
        let mut tx=db.pool.begin().await?;
        sqlx::query("INSERT INTO data_policies(id,organization_id,application_id,name,code,draft) VALUES($1,$2,$3,'notice','notice','[]')").bind(policy).bind(f.org).bind(app).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO data_policy_revisions(policy_id,version,name,code) VALUES($1,1,'notice','notice')").bind(policy).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO data_policy_rules(policy_id,version,resource,action,allow) VALUES($1,1,'notification','publish',$2)").bind(policy).bind(allow).execute(&mut *tx).await?;
        sqlx::query("UPDATE data_policies SET published_version=1 WHERE id=$1").bind(policy).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO position_data_policies(position_id,policy_id,organization_id) SELECT position_id,$1,organization_id FROM membership_position_assignments WHERE membership_id=$2").bind(policy).bind(f.members[0]).execute(&mut *tx).await?;
        tx.commit().await?;
        ensure!(publish(&f.state,&a,app,notice("allowed",f.users[1],f.org)?).await?.delivery_count==1);
        sqlx::query("UPDATE membership_position_assignments SET status='DISABLED' WHERE membership_id=$1").bind(f.members[0]).execute(&db.pool).await?;
        ensure!(publish(&f.state,&a,app,notice("revoked",f.users[1],f.org)?).await.is_err());
        sqlx::query("UPDATE membership_position_assignments SET status='ENABLED' WHERE membership_id=$1").bind(f.members[0]).execute(&db.pool).await?;
        sqlx::query("INSERT INTO membership_customizations(membership_id,organization_id) VALUES($1,$2)").bind(f.members[0]).bind(f.org).execute(&db.pool).await?;
        sqlx::query("INSERT INTO membership_data_restrictions(membership_id,application_id,resource,action,disabled,retain,exclude) VALUES($1,$2,'notification','publish',false,NULL,$3)").bind(f.members[0]).bind(app).bind(json!({"anyOf":[{"allOf":[{"type":"ORGANIZATION_SET","items":[{"id":f.org,"includeDescendants":true}]}]}]})).execute(&db.pool).await?;
        ensure!(publish(&f.state,&a,app,notice("excluded",f.users[1],f.org)?).await.is_err());
        sqlx::query("UPDATE membership_data_restrictions SET exclude=NULL,disabled=true WHERE membership_id=$1").bind(f.members[0]).execute(&db.pool).await?;
        ensure!(publish(&f.state,&a,app,notice("disabled",f.users[1],f.org)?).await.is_err());
        sqlx::query("DELETE FROM membership_data_restrictions WHERE membership_id=$1").bind(f.members[0]).execute(&db.pool).await?;
        sqlx::query("INSERT INTO membership_function_exclusions VALUES($1,$2,$3)").bind(f.members[0]).bind(app).bind(permission).execute(&db.pool).await?;
        ensure!(publish(&f.state,&a,app,notice("function-excluded",f.users[1],f.org)?).await.is_err());
        let count:i64=sqlx::query_scalar("SELECT count(*) FROM notification_publications").fetch_one(&db.pool).await?;
        ensure!(count==1,"denied notifications left committed publications");
        Ok(())
    }.await;
    db.finish(result).await
}
