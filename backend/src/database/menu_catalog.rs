//! 显式维护当前内置菜单；不随服务启动修改目录或普通角色授权。
use anyhow::{ensure, Context, Result};
use sqlx::{postgres::PgPoolOptions, PgPool, Postgres, Transaction};
use uuid::Uuid;

const RETIRED_PERMISSIONS: &[&str] = &[
    "system:data-grant:read",
    "system:data-grant:write",
    "system:deployment:read",
    "system:deployment:write",
    "system:distribution:read",
    "system:distribution:write",
];

/// 本次同步实际写入的记录数；再次执行时各项均为零。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct MenuCatalogResult {
    pub created_menus: u64,
    pub updated_menus: u64,
    pub removed_menus: u64,
    pub added_grants: u64,
}

struct Entry<'a> {
    kind: &'a str,
    title: &'a str,
    path: &'a str,
    icon: &'a str,
    permission: &'a str,
    sort: i32,
}

async fn sync_entry(
    tx: &mut Transaction<'_, Postgres>,
    app: Uuid,
    parent: Option<Uuid>,
    entry: Entry<'_>,
    result: &mut MenuCatalogResult,
) -> Result<Uuid> {
    let entries: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT id,type FROM menus WHERE application_id=$1 AND \
         (($2='DIR' AND type='DIR' AND title=$3) OR ($2='MENU' AND path=$4) \
          OR ($2='BUTTON' AND permission=$5)) FOR UPDATE",
    )
    .bind(app)
    .bind(entry.kind)
    .bind(entry.title)
    .bind(entry.path)
    .bind(entry.permission)
    .fetch_all(&mut **tx)
    .await?;
    ensure!(
        entries.len() <= 1,
        "内置菜单重复，请先在菜单管理中核对：{}",
        entry.title
    );
    if let Some((id, kind)) = entries.first() {
        ensure!(
            kind == entry.kind,
            "内置菜单类型不匹配，请先在菜单管理中核对：{}",
            entry.title
        );
        let id = *id;
        // 既有目录的父级、排序、可见性由管理员维护；只校正读写权限的元数据。
        result.updated_menus += sqlx::query(
            "UPDATE menus SET title=$2,icon=$3,permission=$4 WHERE id=$1 \
             AND (title,COALESCE(icon,''),COALESCE(permission,'')) IS DISTINCT FROM ($2,$3,$4)",
        )
        .bind(id)
        .bind(entry.title)
        .bind(entry.icon)
        .bind(entry.permission)
        .execute(&mut **tx)
        .await?
        .rows_affected();
        return Ok(id);
    }
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO menus(id,application_id,parent_id,type,title,path,icon,permission,sort_order,visible) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)")
        .bind(id).bind(app).bind(parent).bind(entry.kind).bind(entry.title).bind(entry.path)
        .bind(entry.icon).bind(entry.permission).bind(entry.sort).bind(entry.kind != "BUTTON")
        .execute(&mut **tx).await?;
    result.created_menus += 1;
    Ok(id)
}

/// 校正员工、客户内置菜单，移除已撤下的部署/分发按钮，并补齐平台根内置超管授权。
///
/// 仅接受当前结构基线的已初始化平台库。普通租户、子组织和自定义角色不会自动新增
/// 维护或账号安全能力；管理员在授权页面按需要委派。所有写入在一个事务中完成。
pub async fn synchronize_system_menus(pool: &PgPool) -> Result<MenuCatalogResult> {
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE application_permissions SET status='DISABLED' WHERE code=ANY($1) AND application_id IN (SELECT id FROM applications WHERE code='system')")
        .bind(RETIRED_PERMISSIONS).execute(&mut *tx).await?;
    sqlx::query("SET LOCAL search_path = public, pg_temp")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SELECT pg_advisory_xact_lock(764351204988213)")
        .execute(&mut *tx)
        .await?;
    let current: Vec<(i64, Vec<u8>, bool)> =
        sqlx::query_as("SELECT version,checksum,success FROM _sqlx_migrations ORDER BY version")
            .fetch_all(&mut *tx)
            .await
            .context("需要已初始化的当前平台数据库")?;
    let baseline = super::MIGRATIONS
        .iter()
        .next()
        .context("缺少平台结构基线")?;
    ensure!(
        current.len() == 1
            && current[0].0 == baseline.version
            && current[0].1.as_slice() == baseline.checksum.as_ref()
            && current[0].2,
        "平台数据库结构基线不匹配，不能同步菜单"
    );
    let (tenant, root): (Uuid, Uuid) = sqlx::query_as("SELECT t.id,o.id FROM tenants t JOIN organizations o ON o.tenant_id=t.id WHERE t.is_platform AND o.parent_id IS NULL")
        .fetch_one(&mut *tx).await.context("缺少已初始化的平台根组织")?;
    // 与租户授权、菜单目录写入使用相同的行锁。
    sqlx::query("SELECT id FROM tenants WHERE id=$1 FOR NO KEY UPDATE")
        .bind(tenant)
        .execute(&mut *tx)
        .await?;
    let app: Uuid =
        sqlx::query_scalar("SELECT id FROM applications WHERE code='system' FOR NO KEY UPDATE")
            .fetch_one(&mut *tx)
            .await
            .context("缺少系统管理应用")?;
    let roles: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM roles WHERE tenant_id=$1 AND organization_id=$2 AND code='super_admin' AND built_in")
        .bind(tenant).bind(root).fetch_all(&mut *tx).await?;
    ensure!(roles.len() == 1, "平台根内置超管角色缺失或重复");
    let retired: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM menus WHERE application_id=$1 AND type='BUTTON' AND permission=ANY($2) FOR UPDATE")
        .bind(app).bind(RETIRED_PERMISSIONS).fetch_all(&mut *tx).await?;
    let has_children: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM menus WHERE parent_id=ANY($1))")
            .bind(&retired)
            .fetch_one(&mut *tx)
            .await?;
    ensure!(
        !has_children,
        "已撤下的部署或分发按钮仍有子菜单，请先核对层级"
    );
    let mut result = MenuCatalogResult {
        removed_menus: sqlx::query("DELETE FROM menus WHERE id=ANY($1)")
            .bind(&retired)
            .execute(&mut *tx)
            .await?
            .rows_affected(),
        ..MenuCatalogResult::default()
    };
    let directory = sync_entry(
        &mut tx,
        app,
        None,
        Entry {
            kind: "DIR",
            title: "用户与角色",
            path: "",
            icon: "Users",
            permission: "",
            sort: 3,
        },
        &mut result,
    )
    .await?;
    let mut ids = vec![directory];
    let organization_directory = sync_entry(
        &mut tx,
        app,
        None,
        Entry {
            kind: "DIR",
            title: "组织机构",
            path: "",
            icon: "Building2",
            permission: "",
            sort: 2,
        },
        &mut result,
    )
    .await?;
    let platform_directory = sync_entry(
        &mut tx,
        app,
        None,
        Entry {
            kind: "DIR",
            title: "平台配置",
            path: "",
            icon: "Settings",
            permission: "",
            sort: 9,
        },
        &mut result,
    )
    .await?;
    let interface_menu = sync_entry(
        &mut tx,
        app,
        Some(platform_directory),
        Entry {
            kind: "MENU",
            title: "接口管理",
            path: "/system/api-catalog",
            icon: "Webhook",
            permission: "system:interface",
            sort: 11,
        },
        &mut result,
    )
    .await?;
    let interface_write = sync_entry(
        &mut tx,
        app,
        Some(interface_menu),
        Entry {
            kind: "BUTTON",
            title: "维护接口目录",
            path: "",
            icon: "",
            permission: "system:interface:write",
            sort: 1,
        },
        &mut result,
    )
    .await?;
    let interface_verify = sync_entry(
        &mut tx,
        app,
        Some(interface_menu),
        Entry {
            kind: "BUTTON",
            title: "核验执行接入",
            path: "",
            icon: "",
            permission: "system:interface:verify",
            sort: 2,
        },
        &mut result,
    )
    .await?;
    let position_menu = sync_entry(
        &mut tx,
        app,
        Some(organization_directory),
        Entry {
            kind: "MENU",
            title: "岗位管理",
            path: "/system/positions",
            icon: "UserCog",
            permission: "system:position",
            sort: 5,
        },
        &mut result,
    )
    .await?;
    // Preserve grants on the candidate read button when it becomes a route.
    sqlx::query("UPDATE menus SET type='MENU',path='/system/data-policies',parent_id=$2,visible=true WHERE application_id=$1 AND type='BUTTON' AND permission='system:data-policy:read' AND NOT EXISTS(SELECT 1 FROM menus WHERE application_id=$1 AND path='/system/data-policies')")
        .bind(app).bind(organization_directory).execute(&mut *tx).await?;
    ids.push(
        sync_entry(
            &mut tx,
            app,
            Some(organization_directory),
            Entry {
                kind: "MENU",
                title: "数据权限",
                path: "/system/data-policies",
                icon: "ShieldCheck",
                permission: "system:data-policy:read",
                sort: 6,
            },
            &mut result,
        )
        .await?,
    );
    ids.extend([
        organization_directory,
        position_menu,
        interface_menu,
        interface_write,
        interface_verify,
    ]);
    for (path, title, icon, permission, sort, buttons) in [
        (
            "/system/users",
            "员工管理",
            "User",
            "system:user",
            6,
            &[
                ("维护员工成员", "system:user:write"),
                ("分配员工角色", "system:role:assign"),
                ("维护岗位任职", "system:position:assign"),
                ("维护公共策略", "system:data-policy:write"),
                ("发布公共策略", "system:data-policy:publish"),
                ("关联岗位策略", "system:position:data-policy"),
                ("读取个人收缩", "system:member-customization:read"),
                ("维护个人收缩", "system:member-customization:write"),
                ("管理全局账号", "system:account:write"),
                ("重置账号密码", "system:account:reset-password"),
                ("读取有效授权", "system:effective-authorization:read"),
            ][..],
        ),
        (
            "/system/customers",
            "客户管理",
            "UsersRound",
            "system:customer",
            7,
            &[("维护客户成员", "system:customer:write")][..],
        ),
    ] {
        let menu = sync_entry(
            &mut tx,
            app,
            Some(directory),
            Entry {
                kind: "MENU",
                title,
                path,
                icon,
                permission,
                sort,
            },
            &mut result,
        )
        .await?;
        ids.push(menu);
        for (index, (title, permission)) in buttons.iter().enumerate() {
            ids.push(
                sync_entry(
                    &mut tx,
                    app,
                    Some(menu),
                    Entry {
                        kind: "BUTTON",
                        title,
                        path: "",
                        icon: "",
                        permission,
                        sort: index as i32 + 1,
                    },
                    &mut result,
                )
                .await?,
            );
        }
    }
    // 目录曾被移动时，同步补齐实际祖先，避免产生有权限却没有导航的入口。
    let ancestors: Vec<Uuid> = sqlx::query_scalar("WITH RECURSIVE parents AS (SELECT id,parent_id FROM menus WHERE id=ANY($1) UNION SELECT m.id,m.parent_id FROM menus m JOIN parents p ON p.parent_id=m.id WHERE m.application_id=$2) SELECT id FROM parents")
        .bind(&ids).bind(app).fetch_all(&mut *tx).await?;
    for query in [
        "INSERT INTO tenant_applications(tenant_id,application_id) VALUES($1,$2) ON CONFLICT DO NOTHING",
        "INSERT INTO organization_applications(organization_id,application_id) VALUES($1,$2) ON CONFLICT DO NOTHING",
    ].into_iter().zip([tenant,root]) {
        result.added_grants += sqlx::query(query.0).bind(query.1).bind(app).execute(&mut *tx).await?.rows_affected();
    }
    for (query, owner) in [
        ("INSERT INTO tenant_menus(tenant_id,menu_id) SELECT $1,unnest($2::uuid[]) ON CONFLICT DO NOTHING",tenant),
        ("INSERT INTO organization_menus(organization_id,menu_id) SELECT $1,unnest($2::uuid[]) ON CONFLICT DO NOTHING",root),
        ("INSERT INTO role_menus(role_id,menu_id) SELECT $1,unnest($2::uuid[]) ON CONFLICT DO NOTHING",roles[0]),
    ] {
        result.added_grants += sqlx::query(query).bind(owner).bind(&ancestors).execute(&mut *tx).await?.rows_affected();
    }
    super::permissions::initialize_in_tx(&mut tx).await?;
    tx.commit().await?;
    Ok(result)
}

/// 从显式 DATABASE_URL 连接已初始化的平台库，不读取 .env 或修改结构。
pub async fn run_sync_command() -> Result<MenuCatalogResult> {
    let url = std::env::var("DATABASE_URL").context("必须指定 DATABASE_URL")?;
    let options = super::migrate_only::database_options(&url)?;
    ensure!(
        !matches!(
            options.get_database(),
            None | Some("postgres" | "template0" | "template1")
        ),
        "必须指定专用平台数据库"
    );
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(10))
        .connect_with(options)
        .await
        .context("平台菜单同步连接失败")?;
    let result = synchronize_system_menus(&pool).await;
    pool.close().await;
    result
}
