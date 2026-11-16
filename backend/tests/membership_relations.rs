//! Only the explicit task-owned Unix-socket cluster is used. No dotenv or Docker.
use anyhow::{ensure, Context, Result};
use chrono::{Duration, Utc};
use saas_platform_backend::{
    database::{bootstrap::initialize_platform, run_migrations},
    membership_relations::{lock_member, Department, PositionAssignment, Role, StoreError, Target},
};
use sqlx::{
    postgres::{PgConnectOptions, PgPoolOptions},
    Connection, PgConnection, PgPool,
};
use std::{str::FromStr, time::Duration as StdDuration};
use uuid::Uuid;

struct Database {
    pool: PgPool,
    admin: PgPool,
    name: String,
}

impl Database {
    async fn create() -> Result<Self> {
        let options = PgConnectOptions::from_str(
            &std::env::var("PERMISSIONS_PHASE02_TEST_DATABASE_URL")
                .context("explicit owned cluster URL is required")?,
        )?;
        ensure!(options.get_database() == Some("postgres"));
        let expected = std::env::var("PERMISSIONS_PHASE02_TEST_CLUSTER_ID")?;
        let mut connection = PgConnection::connect_with(&options).await?;
        let (cluster, data, local): (String, String, bool) = sqlx::query_as(
            "SELECT system_identifier::text,current_setting('data_directory'),inet_server_addr() IS NULL FROM pg_control_system()",
        ).fetch_one(&mut connection).await?;
        ensure!(
            cluster == expected
                && local
                && data.starts_with("/tmp/rust-saas-phase02-")
                && data.ends_with("/data"),
            "refusing a cluster outside this task's owned Unix-socket environment"
        );
        connection.close().await?;
        let admin = PgPoolOptions::new()
            .max_connections(1)
            .connect_with(options.clone())
            .await?;
        let name = format!("permissions_phase02_{}", Uuid::now_v7().simple());
        sqlx::query(&format!("CREATE DATABASE \"{name}\""))
            .execute(&admin)
            .await?;
        let pool = match PgPoolOptions::new()
            .max_connections(8)
            .connect_with(options.database(&name))
            .await
        {
            Ok(pool) => pool,
            Err(error) => {
                sqlx::query(&format!("DROP DATABASE \"{name}\" WITH (FORCE)"))
                    .execute(&admin)
                    .await?;
                return Err(error.into());
            }
        };
        let database = Self { pool, admin, name };
        if let Err(error) = run_migrations(&database.pool).await {
            database.finish(Err(error)).await?;
            unreachable!("finish propagates the migration error")
        }
        Ok(database)
    }

    async fn finish(self, result: Result<()>) -> Result<()> {
        ensure!(self.name.starts_with("permissions_phase02_") && self.name.len() < 64);
        self.pool.close().await;
        let cleanup = sqlx::query(&format!("DROP DATABASE \"{}\" WITH (FORCE)", self.name))
            .execute(&self.admin)
            .await;
        self.admin.close().await;
        cleanup.context("owned phase02 database cleanup failed")?;
        result
    }
}

struct Fixture {
    target: Target,
    child: Target,
    other: Target,
    customer: Uuid,
    departments: [Uuid; 2],
    foreign_department: Uuid,
    position: Uuid,
    foreign_position: Uuid,
    role: Uuid,
    child_role: Uuid,
    foreign_role: Uuid,
}

async fn fixture(pool: &PgPool) -> Result<Fixture> {
    let tenant = Uuid::now_v7();
    let other_tenant = Uuid::now_v7();
    let org = Uuid::now_v7();
    let child_org = Uuid::now_v7();
    let foreign_org = Uuid::now_v7();
    let user = Uuid::now_v7();
    let member = Uuid::now_v7();
    let child_member = Uuid::now_v7();
    let foreign_member = Uuid::now_v7();
    let customer = Uuid::now_v7();
    let departments = [Uuid::now_v7(), Uuid::now_v7()];
    let foreign_department = Uuid::now_v7();
    let position = Uuid::now_v7();
    let foreign_position = Uuid::now_v7();
    let role = Uuid::now_v7();
    let child_role = Uuid::now_v7();
    let foreign_role = Uuid::now_v7();
    let mut tx = pool.begin().await?;
    for (id, root, name) in [
        (tenant, org, "phase02-main"),
        (other_tenant, foreign_org, "phase02-other"),
    ] {
        sqlx::query("INSERT INTO tenants(id,name,code) VALUES($1,$2,$2)")
            .bind(id)
            .bind(name)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO organizations(id,tenant_id,name) VALUES($1,$2,$3)")
            .bind(root)
            .bind(id)
            .bind(name)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("INSERT INTO organizations(id,tenant_id,parent_id,name) VALUES($1,$2,$3,'child')")
        .bind(child_org)
        .bind(tenant)
        .bind(org)
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO users(id,username,password_hash) VALUES($1,'phase02-member','not-a-login-credential')")
        .bind(user).execute(&mut *tx).await?;
    for (id, organization, kind) in [
        (member, org, "EMPLOYEE"),
        (child_member, child_org, "EMPLOYEE"),
        (foreign_member, foreign_org, "EMPLOYEE"),
        (customer, org, "CUSTOMER"),
    ] {
        sqlx::query(
            "INSERT INTO memberships(id,user_id,organization_id,member_type) VALUES($1,$2,$3,$4)",
        )
        .bind(id)
        .bind(user)
        .bind(organization)
        .bind(kind)
        .execute(&mut *tx)
        .await?;
    }
    for (index, id) in departments.iter().enumerate() {
        sqlx::query("INSERT INTO departments(id,organization_id,name) VALUES($1,$2,$3)")
            .bind(id)
            .bind(org)
            .bind(format!("department-{index}"))
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("INSERT INTO departments(id,organization_id,name) VALUES($1,$2,'foreign')")
        .bind(foreign_department)
        .bind(foreign_org)
        .execute(&mut *tx)
        .await?;
    for (id, organization) in [(position, org), (foreign_position, foreign_org)] {
        sqlx::query("INSERT INTO positions(id,organization_id,name,code) VALUES($1,$2,'position','position')")
            .bind(id).bind(organization).execute(&mut *tx).await?;
    }
    for (id, organization, tenant) in [
        (role, org, tenant),
        (child_role, child_org, tenant),
        (foreign_role, foreign_org, other_tenant),
    ] {
        sqlx::query("INSERT INTO roles(id,organization_id,tenant_id,name) VALUES($1,$2,$3,'role')")
            .bind(id)
            .bind(organization)
            .bind(tenant)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(Fixture {
        target: Target {
            tenant_id: tenant,
            organization_id: org,
            membership_id: member,
        },
        child: Target {
            tenant_id: tenant,
            organization_id: child_org,
            membership_id: child_member,
        },
        other: Target {
            tenant_id: other_tenant,
            organization_id: foreign_org,
            membership_id: foreign_member,
        },
        customer,
        departments,
        foreign_department,
        position,
        foreign_position,
        role,
        child_role,
        foreign_role,
    })
}

async fn department(pool: &PgPool, target: Target, id: Uuid, primary: bool) -> Result<()> {
    sqlx::query("INSERT INTO membership_departments(id,membership_id,organization_id,department_id,is_primary,valid_from) VALUES($1,$2,$3,$4,$5,'2026-01-01T00:00:00Z')")
        .bind(Uuid::now_v7()).bind(target.membership_id).bind(target.organization_id).bind(id).bind(primary)
        .execute(pool).await?;
    Ok(())
}

async fn position(pool: &PgPool, target: Target, id: Uuid, dept: Option<Uuid>) -> Result<()> {
    sqlx::query("INSERT INTO membership_position_assignments(id,membership_id,organization_id,position_id,department_id,valid_from) VALUES($1,$2,$3,$4,$5,'2026-01-01T00:00:00Z')")
        .bind(Uuid::now_v7()).bind(target.membership_id).bind(target.organization_id).bind(id).bind(dept)
        .execute(pool).await?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires explicit task-owned PERMISSIONS_PHASE02_TEST_DATABASE_URL and cluster id"]
async fn relations_enforce_ownership_intervals_and_nullable_department() -> Result<()> {
    let db = Database::create().await?;
    let result = async {
        let f = fixture(&db.pool).await?;
        department(&db.pool,f.target,f.departments[0],true).await?;
        ensure!(department(&db.pool,f.target,f.departments[0],false).await.is_err(),"duplicate department accepted");
        ensure!(department(&db.pool,f.target,f.departments[1],true).await.is_err(),"two primary departments accepted");
        department(&db.pool,f.target,f.departments[1],false).await?;
        ensure!(department(&db.pool,f.target,f.foreign_department,false).await.is_err(),"foreign department accepted");
        let child_department=Uuid::now_v7();
        sqlx::query("INSERT INTO departments(id,organization_id,name) VALUES($1,$2,'child department')")
            .bind(child_department).bind(f.child.organization_id).execute(&db.pool).await?;
        ensure!(department(&db.pool,f.target,child_department,false).await.is_err(),"same-tenant foreign organization department accepted");
        ensure!(department(&db.pool,Target { membership_id:f.customer,..f.target },f.departments[0],false).await.is_err(),"customer employee relation accepted");
        ensure!(department(&db.pool,Target { membership_id:f.other.membership_id,..f.target },f.departments[0],false).await.is_err(),"foreign membership accepted");
        position(&db.pool,f.target,f.position,Some(f.departments[0])).await?;
        position(&db.pool,f.target,f.position,Some(f.departments[1])).await?;
        position(&db.pool,f.target,f.position,None).await?;
        ensure!(position(&db.pool,f.target,f.position,None).await.is_err(),"duplicate NULL assignment accepted");
        ensure!(position(&db.pool,f.target,f.position,Some(f.departments[0])).await.is_err(),"duplicate departmental assignment accepted");
        ensure!(position(&db.pool,f.target,f.foreign_position,None).await.is_err(),"foreign position accepted");
        ensure!(position(&db.pool,f.target,f.position,Some(f.foreign_department)).await.is_err(),"foreign assignment department accepted");
        let no_match:i64=sqlx::query_scalar("SELECT count(*) FROM membership_position_assignments WHERE membership_id=$1 AND department_id=ANY($2)")
            .bind(f.target.membership_id).bind(f.departments.to_vec()).fetch_one(&db.pool).await?;
        ensure!(no_match==2,"organization-level NULL assignment matched department scope");
        let invalid=sqlx::query("UPDATE membership_departments SET valid_until=valid_from WHERE membership_id=$1")
            .bind(f.target.membership_id).execute(&db.pool).await;
        ensure!(invalid.is_err(),"empty interval accepted");
        // Adjacent half-open intervals and ended history must coexist.
        sqlx::query("UPDATE membership_departments SET valid_until='2026-06-01T00:00:00Z' WHERE membership_id=$1 AND department_id=$2")
            .bind(f.target.membership_id).bind(f.departments[0]).execute(&db.pool).await?;
        sqlx::query("INSERT INTO membership_departments(id,membership_id,organization_id,department_id,is_primary,valid_from) VALUES($1,$2,$3,$4,true,'2026-06-01T00:00:00Z')")
            .bind(Uuid::now_v7()).bind(f.target.membership_id).bind(f.target.organization_id).bind(f.departments[0]).execute(&db.pool).await?;
        let history:i64=sqlx::query_scalar("SELECT count(*) FROM membership_departments WHERE membership_id=$1 AND department_id=$2")
            .bind(f.target.membership_id).bind(f.departments[0]).fetch_one(&db.pool).await?;
        ensure!(history==2,"ended history was lost");
        let boundary:i64=sqlx::query_scalar("SELECT count(*) FROM membership_departments WHERE membership_id=$1 AND department_id=$2 AND status='ENABLED' AND tstzrange(valid_from,valid_until,'[)') @> '2026-06-01T00:00:00Z'::timestamptz")
            .bind(f.target.membership_id).bind(f.departments[0]).fetch_one(&db.pool).await?;
        ensure!(boundary==1,"half-open boundary matched both history and new relation");
        let disabled=Uuid::now_v7();
        sqlx::query("INSERT INTO membership_departments(id,membership_id,organization_id,department_id,status,valid_from) VALUES($1,$2,$3,$4,'DISABLED','2026-06-01T00:00:00Z')")
            .bind(disabled).bind(f.target.membership_id).bind(f.target.organization_id).bind(f.departments[0]).execute(&db.pool).await?;
        ensure!(sqlx::query("UPDATE membership_departments SET status='ENABLED' WHERE id=$1").bind(disabled).execute(&db.pool).await.is_err(),"status restore bypassed period uniqueness");
        Ok(())
    }.await;
    db.finish(result).await
}

#[tokio::test]
#[ignore = "requires explicit task-owned PERMISSIONS_PHASE02_TEST_DATABASE_URL and cluster id"]
async fn storage_preserves_identity_and_detects_stale_member_revision() -> Result<()> {
    let db = Database::create().await?;
    let result=async {
        let f=fixture(&db.pool).await?;
        let start=chrono::DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z")?.with_timezone(&Utc);
        let mut tx=db.pool.begin().await?;
        ensure!(matches!(lock_member(&mut tx,Target { tenant_id:f.other.tenant_id,..f.target },1,1).await,Err(StoreError::NotFound)));
        let mut locked=lock_member(&mut tx,f.target,1,1).await?;
        let mut link=Department { id:Uuid::now_v7(),department_id:f.departments[0],is_primary:true,status:"ENABLED".into(),valid_from:start,valid_until:None };
        locked.save_department(&mut tx,&link).await?;
        locked.save_position(&mut tx,&PositionAssignment { id:Uuid::now_v7(),position_id:f.position,department_id:None,status:"ENABLED".into(),valid_from:start,valid_until:None }).await?;
        locked.save_role(&mut tx,&Role { id:Uuid::now_v7(),role_id:f.role,status:"ENABLED".into(),valid_from:start,valid_until:None }).await?;
        link.valid_until=Some(start+Duration::days(1));
        locked.save_department(&mut tx,&link).await?;
        let snapshot=locked.snapshot(&mut tx).await?;
        ensure!(snapshot.version==5 && snapshot.departments==vec![link.clone()] && snapshot.positions.len()==1 && snapshot.roles.len()==1);
        tx.commit().await?;
        let identity:(i64,i64)=sqlx::query_as("SELECT identity_version,relationship_version FROM memberships WHERE id=$1")
            .bind(f.target.membership_id).fetch_one(&db.pool).await?;
        ensure!(identity==(1,5),"relationship change invalidated identity or lost revision");
        let mut tx=db.pool.begin().await?;
        ensure!(matches!(lock_member(&mut tx,f.target,1,1).await,Err(StoreError::Conflict)));
        tx.rollback().await?;
        let mut tx=db.pool.begin().await?;
        let mut child=lock_member(&mut tx,f.child,1,1).await?;
        child.save_role(&mut tx,&Role { id:Uuid::now_v7(),role_id:f.role,status:"ENABLED".into(),valid_from:start,valid_until:None }).await?;
        tx.commit().await?;
        for role in [f.foreign_role,f.child_role,f.role] {
            let mut tx=db.pool.begin().await?;
            let mut current=lock_member(&mut tx,f.target,1,5).await?;
            ensure!(current.save_role(&mut tx,&Role { id:Uuid::now_v7(),role_id:role,status:"ENABLED".into(),valid_from:start,valid_until:None }).await.is_err(),"cross-tenant, descendant or duplicate role accepted");
            tx.rollback().await?;
        }
        ensure!(sqlx::query("UPDATE memberships SET relationship_version=1 WHERE id=$1").bind(f.target.membership_id).execute(&db.pool).await.is_err(),"relationship revision decreased");
        ensure!(sqlx::query("UPDATE memberships SET status='DISABLED' WHERE id=$1").bind(f.target.membership_id).execute(&db.pool).await.is_err(),"status changed without a newer identity generation");
        sqlx::query("UPDATE memberships SET status='DISABLED',identity_version=identity_version+1 WHERE id=$1")
            .bind(f.target.membership_id).execute(&db.pool).await?;
        let mut tx=db.pool.begin().await?;
        ensure!(matches!(lock_member(&mut tx,f.target,2,5).await,Err(StoreError::NotFound)));
        tx.rollback().await?;
        let retained:i64=sqlx::query_scalar("SELECT count(*) FROM membership_departments WHERE membership_id=$1")
            .bind(f.target.membership_id).fetch_one(&db.pool).await?;
        ensure!(retained==1,"disable deleted ended relation history");
        Ok(())
    }.await;
    db.finish(result).await
}

#[tokio::test]
#[ignore = "requires explicit task-owned PERMISSIONS_PHASE02_TEST_DATABASE_URL and cluster id"]
async fn roots_and_relation_duplicates_are_concurrency_safe() -> Result<()> {
    let db = Database::create().await?;
    let result=async {
        let f=fixture(&db.pool).await?;
        let tenant=Uuid::now_v7();
        sqlx::query("INSERT INTO tenants(id,name,code,status) VALUES($1,'root race','root-race','DISABLED')")
            .bind(tenant).execute(&db.pool).await?;
        let insert=|id| sqlx::query("INSERT INTO organizations(id,tenant_id,name) VALUES($1,$2,'racing root')")
            .bind(id).bind(tenant).execute(&db.pool);
        let (a,b)=tokio::time::timeout(StdDuration::from_secs(10),async {
            tokio::join!(insert(Uuid::now_v7()),insert(Uuid::now_v7()))
        }).await?;
        ensure!(a.is_ok()!=b.is_ok(),"concurrent second root was not rejected");
        sqlx::query("UPDATE tenants SET status='ENABLED' WHERE id=$1").bind(tenant).execute(&db.pool).await?;
        for (statement,target) in [("UPDATE organizations SET parent_id=$2 WHERE id=$1",f.child.organization_id),
            ("UPDATE organizations SET tenant_id=$2 WHERE id=$1",f.other.tenant_id)] {
            let error=sqlx::query(statement).bind(f.target.organization_id).bind(target).execute(&db.pool).await.err().context("root identity changed")?;
            ensure!(error.as_database_error().and_then(|error|error.code()).as_deref()==Some("23514"),"root was rejected by an unrelated foreign key or cycle check");
        }
        ensure!(sqlx::query("DELETE FROM organizations WHERE id=$1").bind(f.target.organization_id).execute(&db.pool).await.is_err(),"root independently deleted");
        let missing=sqlx::query("INSERT INTO tenants(id,name,code) VALUES($1,'missing root','missing-root')")
            .bind(Uuid::now_v7()).execute(&db.pool).await;
        ensure!(missing.is_err(),"usable tenant committed without root");
        let (a,b)=tokio::time::timeout(StdDuration::from_secs(10),async {
            tokio::join!(department(&db.pool,f.target,f.departments[0],true),department(&db.pool,f.target,f.departments[1],true))
        }).await?;
        ensure!(a.is_ok()!=b.is_ok(),"concurrent primary departments were accepted");
        let (a,b)=tokio::time::timeout(StdDuration::from_secs(10),async {
            tokio::join!(position(&db.pool,f.target,f.position,None),position(&db.pool,f.target,f.position,None))
        }).await?;
        ensure!(a.is_ok()!=b.is_ok(),"concurrent NULL assignments were accepted");
        // Deleting the owning tenant still permits its root cascade.
        sqlx::query("DELETE FROM tenants WHERE id=$1").bind(tenant).execute(&db.pool).await?;
        Ok(())
    }.await;
    db.finish(result).await
}

#[tokio::test]
#[ignore = "requires explicit task-owned PERMISSIONS_PHASE02_TEST_DATABASE_URL and cluster id"]
async fn fresh_bootstrap_registers_stable_candidate_relations_once() -> Result<()> {
    let db = Database::create().await?;
    let result=async {
        run_migrations(&db.pool).await?;
        let first=initialize_platform(&db.pool,"phase02-admin","Owned-Phase02-Password9!").await?;
        let rows:Vec<(Uuid,String)>=sqlx::query_as("SELECT id,code FROM application_permissions ORDER BY id")
            .fetch_all(&db.pool).await?;
        ensure!(!rows.is_empty());
        let duplicate:(i64,i64)=sqlx::query_as("SELECT (SELECT count(*) FROM menus WHERE permission='system:data-grant:read'),(SELECT count(*) FROM application_permissions WHERE code='system:data-grant:read')")
            .fetch_one(&db.pool).await?;
        ensure!(duplicate==(2,1),"duplicate entrances did not share one logical permission");
        let candidates:(i64,i64,i64)=sqlx::query_as("SELECT (SELECT count(*) FROM membership_roles),(SELECT count(*) FROM membership_position_assignments),(SELECT count(*) FROM organizations WHERE parent_id IS NULL)")
            .fetch_one(&db.pool).await?;
        ensure!(candidates==(1,1,1),"candidate super-admin relations or actual root missing");
        let second=initialize_platform(&db.pool,"phase02-admin","Other-Phase02-Password9!").await?;
        ensure!(first.created && !second.created && first.admin_id==second.admin_id);
        let retained:Vec<(Uuid,String)>=sqlx::query_as("SELECT id,code FROM application_permissions ORDER BY id")
            .fetch_all(&db.pool).await?;
        ensure!(retained==rows,"repeat initialization changed canonical identities");
        let permission=rows[0].0;
        sqlx::query("UPDATE application_permissions SET status='RETIRED' WHERE id=$1").bind(permission).execute(&db.pool).await?;
        ensure!(sqlx::query("DELETE FROM application_permissions WHERE id=$1").bind(permission).execute(&db.pool).await.is_err());
        ensure!(sqlx::query("UPDATE application_permissions SET status='ENABLED' WHERE id=$1").bind(permission).execute(&db.pool).await.is_err());
        let mut tx=db.pool.begin().await?;
        saas_platform_backend::database::permissions::initialize_in_tx(&mut tx).await?;
        tx.commit().await?;
        let status:String=sqlx::query_scalar("SELECT status FROM application_permissions WHERE id=$1").bind(permission).fetch_one(&db.pool).await?;
        ensure!(status=="RETIRED","initialization resurrected a retired permission");
        Ok(())
    }.await;
    db.finish(result).await
}

#[tokio::test]
#[ignore = "requires explicit task-owned PERMISSIONS_PHASE02_TEST_DATABASE_URL and cluster id"]
async fn candidate_schema_fingerprint_tracks_relations_and_constraints() -> Result<()> {
    let db = Database::create().await?;
    let result = async {
        let material = include_str!("../src/database/schema_material.sql");
        let before: serde_json::Value = sqlx::query_scalar(material).fetch_one(&db.pool).await?;
        let serialized = before.to_string();
        for name in ["membership_departments", "membership_position_assignments", "membership_roles",
            "application_permissions", "application_permission_dependencies", "membership_positions_organization_unique",
            "membership_departments_primary_unique", "tenants_actual_root", "organizations_root_identity"] {
            ensure!(serialized.contains(name),"schema fingerprint omits {name}");
        }
        run_migrations(&db.pool).await?;
        let repeated: serde_json::Value = sqlx::query_scalar(material).fetch_one(&db.pool).await?;
        ensure!(before==repeated,"repeat migration changed the structure fingerprint");
        sqlx::query("ALTER TABLE membership_departments DROP CONSTRAINT membership_departments_primary_unique")
            .execute(&db.pool).await?;
        let changed: serde_json::Value = sqlx::query_scalar(material).fetch_one(&db.pool).await?;
        ensure!(before!=changed,"constraint drift did not change the current catalog fingerprint");
        Ok(())
    }.await;
    db.finish(result).await
}
