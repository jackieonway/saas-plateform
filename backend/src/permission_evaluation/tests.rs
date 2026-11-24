use super::*;
use chrono::{Duration, TimeZone};
use serde_json::json;

fn id(n: u128) -> Uuid {
    Uuid::from_u128(0x019a0000000070008000000000000000 + n)
}
fn at() -> DateTime<Utc> {
    Utc.timestamp_opt(1_800_000_000, 0).unwrap()
}
fn binding() -> EmployeeBinding {
    EmployeeBinding {
        user: id(1),
        tenant: id(2),
        organization: id(3),
        member: id(4),
        identity_version: 1,
        account_version: 1,
        session: id(5),
        credential_expires: at() + Duration::minutes(5),
    }
}
fn function(n: u128, code: &str) -> Function {
    Function {
        id: id(n),
        code: code.into(),
        label: Some("测试功能".into()),
        roles: BTreeSet::from([id(50)]),
        within_ceiling: true,
        excluded: false,
        requires: BTreeSet::new(),
    }
}
fn allow(value: serde_json::Value) -> Allow {
    serde_json::from_value(json!({"anyOf":[{"allOf":[value]}]})).unwrap()
}
fn department(relation: &str) -> Allow {
    allow(json!({"type":"DEPARTMENT_RELATION","relation":relation,"target":"MEMBER_DEPARTMENTS"}))
}
fn org(relation: &str) -> Allow {
    allow(json!({"type":"ORGANIZATION_RELATION","relation":relation}))
}
fn source(n: u128, position: u128, dept: Option<u128>, resource: &str, allow: Allow) -> Source {
    Source {
        assignment: id(n),
        position: id(position),
        department: dept.map(id),
        policy: id(n + 100),
        revision: 1,
        rule: model::Rule {
            resource: resource.into(),
            action: "read".into(),
            allow,
        },
    }
}
fn snapshot() -> Snapshot {
    Snapshot {
        deadline: at() + Duration::minutes(2),
        platform_root: false,
        tenant_root: true,
        organization_kind: "COMPANY".into(),
        application_available: true,
        native: true,
        organizations: vec![
            TreeNode {
                id: id(3),
                parent: None,
            },
            TreeNode {
                id: id(6),
                parent: Some(id(3)),
            },
        ],
        departments: vec![
            TreeNode {
                id: id(10),
                parent: None,
            },
            TreeNode {
                id: id(11),
                parent: None,
            },
            TreeNode {
                id: id(12),
                parent: Some(id(10)),
            },
        ],
        member_departments: BTreeSet::from([id(10), id(11)]),
        functions: vec![function(60, "system:user"), function(61, "system:customer")],
        sources: vec![],
        restrictions: vec![],
        dependency_revision: json!([]),
    }
}
fn row(dept: Option<u128>) -> MemberRow {
    MemberRow {
        member: id(70),
        tenant: id(2),
        organization: id(3),
        kind: MemberKind::Employee,
        departments: dept.map(id).into_iter().collect(),
    }
}
fn run(s: Snapshot) -> Evaluation {
    evaluate(s, binding(), id(7), &json!({}), at()).unwrap()
}

#[test]
fn list_and_detail_queries_do_not_borrow_each_others_scope() {
    let mut s = snapshot();
    let denied = run(s.clone());
    let list_denied = denied.member_filter_sql("m", "o", "read").unwrap();
    let detail_denied = denied.member_filter_sql("m", "o", "detail").unwrap();
    let mut detail = source(20, 30, None, "employee-member", org("CURRENT_ORG"));
    detail.rule.action = "detail".into();
    s.sources.push(detail);
    let detail_only = run(s.clone());
    assert_eq!(
        detail_only.member_filter_sql("m", "o", "read").unwrap(),
        list_denied
    );
    assert_ne!(
        detail_only.member_filter_sql("m", "o", "detail").unwrap(),
        detail_denied
    );
    s.restrictions.push(Restriction {
        resource: "employee-member".into(),
        action: "detail".into(),
        disabled: true,
        retain: None,
        exclude: None,
    });
    let closed = run(s);
    assert_eq!(
        closed.member_filter_sql("m", "o", "detail").unwrap(),
        detail_denied
    );
    assert!(closed.member_filter_sql("m", "o", "delete").is_err());
}

#[test]
fn each_assignment_binds_before_union_and_resources_remain_separate() {
    let mut s = snapshot();
    s.sources = vec![
        source(
            20,
            30,
            Some(10),
            "employee-member",
            department("ASSIGNMENT_DEPARTMENT_SUBTREE"),
        ),
        source(
            21,
            30,
            Some(11),
            "employee-member",
            department("ASSIGNMENT_DEPARTMENT"),
        ),
        source(22, 31, None, "customer-member", org("CURRENT_ORG")),
    ];
    let result = run(s.clone());
    for d in [10, 11, 12] {
        assert!(result.permits_member_read(&row(Some(d)), at()));
    }
    assert!(!result.permits_member_read(&row(None), at()));
    assert_eq!(
        result.data["employee-member"]["read"].sources[0].predicate,
        Predicate(vec![vec![Atom::Departments(BTreeSet::from([
            id(10),
            id(12)
        ]))]])
    );
    assert_eq!(
        result.data["employee-member"]["read"].sources[1].predicate,
        Predicate(vec![vec![Atom::Departments(BTreeSet::from([id(11)]))]])
    );
    // A department match cannot transfer to the other resource or substitute for a missing function.
    let mut customer = row(Some(10));
    customer.kind = MemberKind::Customer;
    customer.organization = id(6);
    assert!(!result.permits_member_read(&customer, at()));
    s.sources[0].department = None;
    s.departments.retain(|d| d.id != id(11));
    let result = run(s);
    assert!(!result.permits_member_read(&row(Some(10)), at()));
    assert!(!result.permits_member_read(&row(Some(11)), at()));
}

#[test]
fn organization_subtree_defaults_to_downward_visibility_and_never_crosses_tenant() {
    let mut s = snapshot();
    s.sources.push(source(
        20,
        30,
        None,
        "employee-member",
        org("CURRENT_ORG_SUBTREE"),
    ));
    let result = run(s.clone());
    let mut child = row(None);
    child.organization = id(6);
    assert!(result.permits_member_read(&row(None), at()));
    assert!(result.permits_member_read(&child, at()));
    let mut other_tenant = row(None);
    other_tenant.organization = id(6);
    other_tenant.tenant = id(99);
    assert!(!result.permits_member_read(&other_tenant, at()));
    let mut excluded = s.clone();
    excluded.restrictions.push(Restriction {
        resource: "employee-member".into(),
        action: "read".into(),
        disabled: false,
        retain: None,
        exclude: Some(allow(
            json!({"type":"ORGANIZATION_SET","items":[{"id":id(6),"includeDescendants":true}]}),
        )),
    });
    assert!(!run(excluded).permits_member_read(&child, at()));
    s.sources[0].rule.allow = org("TENANT_WITHIN_CEILING");
    let tenant = run(s.clone());
    assert!(tenant.permits_member_read(&child, at()));
    let mut outside_ceiling = row(None);
    outside_ceiling.organization = id(99);
    outside_ceiling.organization = id(99);
    assert!(!tenant.permits_member_read(&outside_ceiling, at()));
}

#[test]
fn dual_perspective_uses_same_policy_predicate_without_expansion() {
    let mut s = snapshot();
    s.sources.push(source(
        20,
        30,
        Some(10),
        "employee-member",
        department("ASSIGNMENT_DEPARTMENT"),
    ));
    let evaluation = run(s);
    let predicate = &evaluation.data["employee-member"]["read"].sources[0].predicate;
    let origin = predicate.bind_query_perspective(QueryPerspective::Origin);
    let current = predicate.bind_query_perspective(QueryPerspective::CurrentAssignment);
    let union = predicate.bind_query_perspective(QueryPerspective::Union);
    assert_eq!(origin, QueryPerspectiveBinding::Origin(predicate));
    assert_eq!(
        current,
        QueryPerspectiveBinding::CurrentAssignment(predicate)
    );
    assert_eq!(union, QueryPerspectiveBinding::Union(predicate, predicate));
    // The selector binds the same authoritative predicate; it cannot invent a broader policy.
    assert_eq!(
        predicate,
        &evaluation.data["employee-member"]["read"].sources[0].predicate
    );
}

#[test]
fn restrictions_only_narrow_and_cover_new_sources() {
    let mut s = snapshot();
    assert!(!run(s.clone()).permits_member_read(&row(Some(10)), at()));
    s.sources.push(source(
        20,
        30,
        None,
        "employee-member",
        department("MEMBER_DEPARTMENTS"),
    ));
    assert!(!run(s.clone()).permits_member_read(&row(Some(12)), at()));
    s.sources[0].rule.allow = department("MEMBER_DEPARTMENT_SUBTREES");
    s.departments.push(TreeNode {
        id: id(13),
        parent: Some(id(10)),
    });
    s.sources
        .push(source(21, 31, None, "employee-member", org("CURRENT_ORG")));
    let before = run(s.clone());
    s.restrictions.push(Restriction{resource:"employee-member".into(),action:"read".into(),disabled:false,retain:Some(allow(json!({"type":"DEPARTMENT_SET","target":"MEMBER_DEPARTMENTS","items":[{"id":id(10),"includeDescendants":true}]}))),exclude:Some(allow(json!({"type":"DEPARTMENT_SET","target":"MEMBER_DEPARTMENTS","items":[{"id":id(12),"includeDescendants":false}]})))});
    let after = run(s.clone());
    for d in [None, Some(10), Some(11), Some(12), Some(13)] {
        assert!(
            !after.permits_member_read(&row(d), at()) || before.permits_member_read(&row(d), at())
        );
    }
    assert!(after.permits_member_read(&row(Some(13)), at()));
    assert!(!after.permits_member_read(&row(Some(12)), at()));
    s.functions[0].excluded = true;
    s.functions[0].roles.insert(id(51));
    assert!(!run(s.clone()).permits_member_read(&row(Some(13)), at()));
    s.functions[0].excluded = false;
    s.restrictions[0].disabled = true;
    assert!(!run(s).permits_member_read(&row(Some(13)), at()));
}

#[test]
fn common_domains_require_root_role_and_no_exclusion_and_versions_are_identity_bound() {
    let mut s = snapshot();
    s.functions.push(function(62, "system:settings"));
    let original = run(s.clone());
    assert!(!original.permits_platform_operation(PlatformOperation::Settings, at()));
    assert!(original.permits_registered_tenant_operation(id(2), "system:user", at()));
    assert!(!original.permits_registered_tenant_operation(id(8), "system:user", at()));
    s.platform_root = true;
    assert!(run(s.clone()).permits_platform_operation(PlatformOperation::Settings, at()));
    s.functions[2].roles.clear();
    assert!(!run(s.clone()).permits_platform_operation(PlatformOperation::Settings, at()));
    s.functions[2].roles.insert(id(51));
    s.functions[2].excluded = true;
    assert!(!run(s.clone()).permits_platform_operation(PlatformOperation::Settings, at()));
    let mut other = binding();
    other.member = id(99);
    other.organization = id(6);
    s.platform_root = false;
    s.tenant_root = false;
    let result = evaluate(s.clone(), other, id(7), &json!({}), at()).unwrap();
    assert_ne!(result.version(), original.version());
    assert!(!result.permits_registered_tenant_operation(id(2), "system:user", at()));
    assert!(!original.permits_registered_tenant_operation(
        id(2),
        "system:user",
        original.expires_at()
    ));
    assert!(evaluate(s, other, id(7), &json!({}), original.expires_at()).is_err());
}

#[tokio::test]
#[ignore = "requires explicit owned PostgreSQL fixture"]
async fn postgres_authoritative_snapshot() -> anyhow::Result<()> {
    use crate::membership_relation_management::tests::{fixture, Database};
    use anyhow::ensure;
    let db = Database::create().await?;
    let result = async {
        let pool = &db.pool;
        let f = fixture(pool).await?;
        let app: Uuid = sqlx::query_scalar("SELECT id FROM applications WHERE code='system'")
            .fetch_one(pool).await?;
        let mut bindings = Vec::new();
        for (organization, member) in [(f.org, f.members[0]), (f.child, f.members[2])] {
            let session = crate::sso_test_fixture::session(pool, f.users[0], f.tenant, organization).await?;
            let (identity_version, account_version): (i64,i64) = sqlx::query_as("SELECT identity_version,account_version FROM platform_sessions WHERE id=$1").bind(session).fetch_one(pool).await?;
            bindings.push(EmployeeBinding { user:f.users[0], tenant:f.tenant, organization, member, identity_version, account_version, session, credential_expires:Utc::now()+Duration::minutes(15) });
        }
        let [root, child] = bindings.try_into().unwrap();
        let load_root = || load(&f.state, Principal::Employee(root), app);
        for p in [Principal::Customer, Principal::Machine] {
            ensure!(matches!(load(&f.state,p,app).await, Err(AppError::Forbidden(_))));
        }
        let before = load_root().await?;
        ensure!(!before.function("system:user"));
        let role = f.roles[0];
        let d = f.departments[0];
        let p = f.positions[0];
        let boundary = Utc::now()+Duration::minutes(2);
        let policy = Uuid::now_v7();
        let mut tx = pool.begin().await?;
        sqlx::query("INSERT INTO application_permissions(id,application_id,code,kind) VALUES($1,$2,'system:user','PAGE') ON CONFLICT (application_id,code) DO NOTHING")
            .bind(Uuid::now_v7()).bind(app).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO role_menus(role_id,menu_id) SELECT $1,id FROM menus WHERE application_id=$2 AND permission='system:user'")
            .bind(role).bind(app).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO membership_roles(id,membership_id,organization_id,tenant_id,role_id,valid_from) VALUES($1,$2,$3,$4,$5,now()-interval '1 minute')")
            .bind(Uuid::now_v7()).bind(root.member).bind(root.organization).bind(root.tenant).bind(role).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO membership_departments(id,membership_id,organization_id,department_id,valid_from) VALUES($1,$2,$3,$4,now()-interval '1 minute')")
            .bind(Uuid::now_v7()).bind(root.member).bind(root.organization).bind(d).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO membership_position_assignments(id,membership_id,organization_id,position_id,department_id,valid_from,valid_until) VALUES($1,$2,$3,$4,$5,now()-interval '1 minute',$6)")
            .bind(Uuid::now_v7()).bind(root.member).bind(root.organization).bind(p).bind(d).bind(boundary).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO data_policies(id,organization_id,application_id,name,code,draft) VALUES($1,$2,$3,'candidate','candidate','[]')")
            .bind(policy).bind(root.organization).bind(app).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO data_policy_revisions(policy_id,version,name,code) VALUES($1,1,'candidate','candidate')")
            .bind(policy).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO data_policy_rules(policy_id,version,resource,action,allow) VALUES($1,1,'employee-member','read',$2)")
            .bind(policy).bind(serde_json::to_value(department("ASSIGNMENT_DEPARTMENT_SUBTREE"))?).execute(&mut *tx).await?;
        sqlx::query("UPDATE data_policies SET published_version=1 WHERE id=$1").bind(policy).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO position_data_policies(position_id,policy_id,organization_id) VALUES($1,$2,$3)")
            .bind(p).bind(policy).bind(root.organization).execute(&mut *tx).await?;
        tx.commit().await?;
        let row = MemberRow { member:root.member, tenant:root.tenant, organization:root.organization, kind:MemberKind::Employee, departments:BTreeSet::from([d]) };
        let active = load_root().await?;
        ensure!(active.permits_member_read(&row,Utc::now()));
        // 列表有来源，详情无来源时，真实 SQL 仍必须拒绝详情，不能借用列表授权。
        let list_filter=active.member_filter_sql("m","o","read")?;
        let detail_filter=active.member_filter_sql("m","o","detail")?;
        let list_count: i64=sqlx::query_scalar(&format!("SELECT count(*) FROM memberships m JOIN organizations o ON o.id=m.organization_id WHERE {list_filter}")).fetch_one(pool).await?;
        let detail_count: i64=sqlx::query_scalar(&format!("SELECT count(*) FROM memberships m JOIN organizations o ON o.id=m.organization_id WHERE {detail_filter}")).fetch_one(pool).await?;
        ensure!(list_count>0 && detail_count==0,"查询接口错误借用了另一接口的数据来源");

        ensure!(active.expires_at().timestamp_micros()==boundary.timestamp_micros());
        ensure!(!active.permits_member_read(&row,active.expires_at()));
        ensure!(active.version()!=before.version() && active.version()==load_root().await?.version());
        let child_only = load(&f.state,Principal::Employee(child),app).await?;
        ensure!(child_only.version()!=active.version() && !child_only.function("system:user"));
        ensure!(load(&f.state,Principal::Employee(EmployeeBinding{session:child.session,..root}),app).await.is_err());
        for (table, id) in [("departments",d),("positions",p),("data_policies",policy)] {
            sqlx::query(&format!("UPDATE {table} SET status='DISABLED' WHERE id=$1")).bind(id).execute(pool).await?;
            let disabled = load_root().await?;
            ensure!(!disabled.permits_member_read(&row,Utc::now()) && disabled.version()!=active.version());
            sqlx::query(&format!("UPDATE {table} SET status='ENABLED' WHERE id=$1")).bind(id).execute(pool).await?;
        }
        sqlx::query("INSERT INTO membership_customizations(membership_id,organization_id,revision) VALUES($1,$2,1)")
            .bind(root.member).bind(root.organization).execute(pool).await?;
        sqlx::query("INSERT INTO membership_data_restrictions(membership_id,application_id,resource,action,disabled) VALUES($1,$2,'employee-member','read',true)")
            .bind(root.member).bind(app).execute(pool).await?;
        ensure!(!load_root().await?.permits_member_read(&row,Utc::now()));
        ensure!(child_only.version()==load(&f.state,Principal::Employee(child),app).await?.version());
        sqlx::query("UPDATE memberships SET status='DISABLED',identity_version=identity_version+1 WHERE id=$1").bind(root.member).execute(pool).await?;
        ensure!(load_root().await.is_err());
        // An already computed allow must never be reused on an authoritative read error.
        let failed_pool = sqlx::PgPool::connect_lazy("postgresql://unused/unused")?;
        failed_pool.close().await;
        ensure!(matches!(store::load(&failed_pool,root,app).await, Err(AppError::Unavailable)));
        Ok(())
    }.await;
    db.finish(result).await
}

#[test]
fn phase09_resource_grants_preserve_complete_semantics() {
    let mut s = snapshot();
    s.sources = vec![
        source(20, 30, None, "employee-member", org("CURRENT_ORG")),
        source(21, 31, None, "employee-member", org("CURRENT_ORG_SUBTREE")),
    ];
    let result = run(s.clone());
    assert_eq!(
        result.resource_grants(at()).unwrap(),
        vec![(
            "employee-member".into(),
            "read".into(),
            "ORG_SUBTREE".into()
        )]
    );
    assert!(result.resource_grants(result.expires_at()).is_err());
    s.functions[0].excluded = true;
    assert!(run(s.clone()).resource_grants(at()).unwrap().is_empty());
    s.functions[0].excluded = false;
    s.restrictions = vec![Restriction {
        resource: "employee-member".into(),
        action: "read".into(),
        disabled: true,
        retain: None,
        exclude: None,
    }];
    assert!(run(s.clone()).resource_grants(at()).unwrap().is_empty());
    s.restrictions[0].disabled = false;
    s.restrictions[0].retain = Some(org("CURRENT_ORG"));
    assert!(run(s.clone()).resource_grants(at()).is_err());
    s.restrictions.clear();
    s.sources[0].rule.allow = department("MEMBER_DEPARTMENTS");
    assert!(run(s.clone()).resource_grants(at()).is_err());
    s.sources.clear();
    assert!(run(s.clone()).resource_grants(at()).unwrap().is_empty());
    s.sources.push(source(
        20,
        30,
        None,
        "employee-member",
        Allow { any_of: vec![] },
    ));
    assert!(run(s).resource_grants(at()).unwrap().is_empty());
}

#[tokio::test]
#[ignore = "requires owned PERMISSIONS_PHASE03 database and cluster"]
async fn phase09_native_list_count_and_independent_details() -> anyhow::Result<()> {
    use crate::membership_relation_management::tests::{self as fixture, Database};
    use anyhow::ensure;
    use axum::http::{Method, StatusCode};
    let db = Database::create().await?;
    let result=async {
        let f=fixture::fixture(&db.pool).await?;
        let app:Uuid=sqlx::query_scalar("SELECT id FROM applications WHERE code='system'").fetch_one(&db.pool).await?;
        let (_,policy)=fixture::native_source(&db.pool,f.members[0],app,json!({"anyOf":[{"allOf":[{"type":"SUBJECT_RELATION","relation":"MEMBER_SELF"}]}]})).await?;
        // Detail is a separate registered operation, never inferred from read.
        let mut tx=db.pool.begin().await?;
        sqlx::query("INSERT INTO data_policy_revisions(policy_id,version,name,code) VALUES($1,2,'reader','reader')").bind(policy).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO data_policy_rules(policy_id,version,resource,action,allow) SELECT policy_id,2,resource,a.action,allow FROM data_policy_rules CROSS JOIN (VALUES ('read'),('detail')) a(action) WHERE policy_id=$1 AND version=1").bind(policy).execute(&mut *tx).await?;
        sqlx::query("UPDATE data_policies SET published_version=2 WHERE id=$1").bind(policy).execute(&mut *tx).await?;
        tx.commit().await?;

        let token=crate::sso_test_fixture::token(&db.pool,f.users[0],f.tenant,f.org,&f.state.config.jwt_secret).await?;
        let call=|path:String,status|{let f=&f;let token=&token; async move{fixture::call(f,token,Method::GET,&path,serde_json::Value::Null,status).await}};
        let members=call("/api/memberships?memberType=EMPLOYEE".into(),StatusCode::OK).await?;
        ensure!(members["total"]==1 && members["records"][0]["id"]==json!(f.members[0]));
        call(format!("/api/memberships/{}",f.members[0]),StatusCode::OK).await?;
        call(format!("/api/memberships/{}",f.members[1]),StatusCode::NOT_FOUND).await?;
        call(format!("/api/memberships/{}",f.members[2]),StatusCode::NOT_FOUND).await?;
        let accounts=call("/api/users?memberType=EMPLOYEE".into(),StatusCode::OK).await?;
        ensure!(accounts["total"]==1 && accounts["records"][0]["id"]==json!(f.users[0]));
        let menus=call(format!("/api/auth/menus?applicationId={app}"),StatusCode::OK).await?;
        ensure!(menus.to_string().contains("system:user"));
        sqlx::query("INSERT INTO membership_customizations(membership_id,organization_id) VALUES($1,$2)").bind(f.members[0]).bind(f.org).execute(&db.pool).await?;
        sqlx::query("INSERT INTO membership_data_restrictions(membership_id,application_id,resource,action,disabled) VALUES($1,$2,'employee-member','read',true)").bind(f.members[0]).bind(app).execute(&db.pool).await?;
        ensure!(call("/api/memberships?memberType=EMPLOYEE".into(),StatusCode::OK).await?["total"]==0);
        ensure!(call("/api/users?memberType=EMPLOYEE".into(),StatusCode::OK).await?["total"]==0);
        call(format!("/api/memberships/{}",f.members[0]),StatusCode::OK).await?;
        sqlx::query("INSERT INTO membership_data_restrictions(membership_id,application_id,resource,action,disabled) VALUES($1,$2,'employee-member','detail',true)").bind(f.members[0]).bind(app).execute(&db.pool).await?;
        call(format!("/api/memberships/{}",f.members[0]),StatusCode::NOT_FOUND).await?;
        sqlx::query("INSERT INTO membership_function_exclusions(membership_id,application_id,permission_id) SELECT $1,$2,id FROM application_permissions WHERE application_id=$2 AND code='system:user'").bind(f.members[0]).bind(app).execute(&db.pool).await?;
        call("/api/memberships?memberType=EMPLOYEE".into(),StatusCode::FORBIDDEN).await?;
        let rows=call(format!("/api/auth/menus?applicationId={app}"),StatusCode::OK).await?;
        ensure!(!rows.to_string().contains("system:user"));
        Ok(())
    }.await;
    db.finish(result).await
}

#[test]
fn phase11_empty_departments_tenant_ceiling_and_platform_tenant_separation() {
    let mut s = snapshot();
    s.member_departments.clear();
    s.sources = vec![source(
        20,
        30,
        None,
        "employee-member",
        department("MEMBER_DEPARTMENT_SUBTREES"),
    )];
    assert!(!run(s.clone()).permits_member_read(&row(Some(10)), at()));
    assert!(!run(s.clone()).permits_member_read(&row(None), at()));
    s.sources[0].rule.allow = org("TENANT_WITHIN_CEILING");
    let result = run(s.clone());
    assert!(result.permits_member_read(&row(None), at()));
    let mut outside = row(None);
    outside.organization = id(99);
    assert!(!result.permits_member_read(&outside, at()));
    outside = row(None);
    outside.tenant = id(98);
    assert!(!result.permits_member_read(&outside, at()));
    s.platform_root = true;
    let platform = run(s);
    assert!(!platform.permits_registered_tenant_operation(id(98), "system:user", at()));
    assert!(platform.permits_registered_tenant_operation(id(2), "system:user", at()));
}
