//! Outer employee proof and kernel evaluation share one read-only MVCC snapshot.
//! A separate transaction is required for the final fresh check.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    app_token::AppTokenInfo,
    error::AppError,
    permission_evaluation::{self, EmployeeBinding, Principal},
};

#[derive(Serialize, Deserialize)]
pub(super) struct ContextRows {
    pub business_expires_at: Option<chrono::DateTime<chrono::Utc>>,
    pub identity: (String, String, String, String, String, String, String, bool),
    pub menu_rows: Vec<Value>,
    pub roles: Vec<(Uuid, String, String)>,
    pub grants: Vec<(String, String, String)>,
    #[serde(deserialize_with = "crate::util::uuid7::deserialize_vec")]
    pub subtree: Vec<Uuid>,
    pub can_manage_platform: bool,
    pub runtime: (String, String, String, Option<String>, Option<Uuid>),
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub authorization_version: String,
}

/// All SQL and database row shapes remain in the executable's private adapter.
pub(super) async fn load(
    pool: &PgPool,
    binding: &AppTokenInfo,
    environment: &str,
    capabilities: &Value,
) -> Result<ContextRows, AppError> {
    if binding.member_type != "EMPLOYEE" {
        return Err(AppError::forbidden("客户身份不能读取员工授权投影"));
    }
    let timer = crate::observability::stages().timer(operational_telemetry::Stage::BusinessSql);
    let result = load_inner(pool, binding, environment, capabilities, true).await;
    timer.finish(crate::observability::outcome(&result));
    result
}

pub(super) async fn load_resource(
    pool: &PgPool,
    binding: &AppTokenInfo,
    environment: &str,
    capabilities: &Value,
) -> Result<ContextRows, AppError> {
    if binding.member_type != "EMPLOYEE" {
        return Err(AppError::forbidden("资源员工上下文拒绝客户身份"));
    }
    load_inner(pool, binding, environment, capabilities, false).await
}

async fn load_inner(
    pool: &PgPool,
    binding: &AppTokenInfo,
    environment: &str,
    capabilities: &Value,
    platform_session: bool,
) -> Result<ContextRows, AppError> {
    let menu_guard = crate::grant_policy::menu_guard("$1", "m.id");
    let sql = format!(
        r#"
WITH identity_row AS (
    SELECT u.username,COALESCE(u.real_name,'') AS real_name,t.code,t.name AS tenant_name,
      o.name AS org_name,COALESCE(org_path(o.id),'') AS org_path,a.name AS app_name,u.is_super_admin,
      LEAST(t.expires_at,org_chain_expires_at(o.id)) AS business_expires_at
    FROM users u JOIN tenants t ON t.id=$3
      JOIN organizations o ON o.id=$1 AND o.tenant_id=t.id JOIN applications a ON a.id=$4
      LEFT JOIN platform_sessions s ON s.id=$9 AND s.user_id=u.id AND s.tenant_id=t.id
        AND s.organization_id=o.id AND s.membership_id=$6 AND s.member_type='EMPLOYEE'
        AND s.identity_version=$7 AND s.account_version=$8 AND platform_session_active(s.id)
    WHERE u.id=$2 AND a.status='ENABLED' AND 'EMPLOYEE'=ANY(a.allowed_member_types)
      AND (($10 AND s.id IS NOT NULL) OR (NOT $10 AND identity_binding_active(u.id,t.id,o.id,$8,$6,'EMPLOYEE',$7)))
      AND EXISTS(SELECT 1 FROM tenant_applications WHERE tenant_id=t.id AND application_id=a.id)
      AND EXISTS(SELECT 1 FROM organization_applications WHERE organization_id=o.id AND application_id=a.id)
), role_rows(id,name,code) AS (
    WITH RECURSIVE anc AS (
      SELECT id,parent_id FROM organizations WHERE id=$1 AND tenant_id=$3
      UNION SELECT o.id,o.parent_id FROM organizations o JOIN anc ON anc.parent_id=o.id WHERE o.tenant_id=$3
    ) SELECT DISTINCT r.id,r.name,COALESCE(r.code,'')
    FROM membership_roles mr JOIN roles r ON r.id=mr.role_id AND r.status='ENABLED' AND r.tenant_id=$3
      JOIN anc ON anc.id=r.organization_id JOIN role_menus rm ON rm.role_id=r.id
      JOIN menus m ON m.id=rm.menu_id AND m.application_id=$4 AND m.status='ENABLED'
      JOIN tenant_menus tm ON tm.menu_id=m.id AND tm.tenant_id=$3
      JOIN organization_menus om ON om.menu_id=m.id AND om.organization_id=$1
    WHERE mr.membership_id=$6 AND mr.organization_id=$1 AND mr.tenant_id=$3
      AND mr.status='ENABLED' AND mr.valid_from<=statement_timestamp()
      AND (mr.valid_until IS NULL OR mr.valid_until>statement_timestamp())
      AND ({menu_guard}) ORDER BY r.id
), menu_rows AS (
    SELECT DISTINCT m.id,m.parent_id,m.type,m.title,COALESCE(m.path,'') AS path,
      COALESCE(m.icon,'') AS icon,COALESCE(m.permission,'') AS permission,m.link_url,m.link_target,
      m.sort_order,m.visible,m.created_at
    FROM role_rows r JOIN role_menus rm ON rm.role_id=r.id JOIN menus m ON m.id=rm.menu_id
      JOIN tenant_menus tm ON tm.menu_id=m.id AND tm.tenant_id=$3
      JOIN organization_menus om ON om.menu_id=m.id AND om.organization_id=$1
    WHERE m.application_id=$4 AND m.status='ENABLED' AND ({menu_guard})
), subtree AS (
    WITH RECURSIVE descendants AS (
      SELECT id,tenant_id FROM organizations WHERE id=$1 AND tenant_id=$3
        AND status='ENABLED' AND (expires_at IS NULL OR expires_at>now())
      UNION SELECT child.id,child.tenant_id FROM organizations child JOIN descendants parent ON child.parent_id=parent.id
      WHERE child.tenant_id=$3 AND child.status='ENABLED' AND (child.expires_at IS NULL OR child.expires_at>now())
    ) SELECT id FROM descendants ORDER BY id
), runtime AS (
    SELECT runtime_mode,entry_type,entry_url,version,id FROM application_effective_entry($4,$5)
)
SELECT jsonb_build_object(
 'business_expires_at',LEAST((SELECT business_expires_at FROM identity_row),(SELECT min(org_chain_expires_at(id)) FROM subtree)),
 'identity',(SELECT jsonb_build_array(username,real_name,code,tenant_name,org_name,org_path,app_name,is_super_admin) FROM identity_row),
 'menu_rows',COALESCE((SELECT jsonb_agg(jsonb_build_object('id',id,'parentId',parent_id,'type',type,'title',title,
   'path',path,'icon',icon,'permission',permission,'linkUrl',link_url,'linkTarget',link_target,'sortOrder',sort_order,'visible',visible)
   ORDER BY sort_order,created_at) FROM menu_rows),'[]'::jsonb),
 'roles',COALESCE((SELECT jsonb_agg(jsonb_build_array(id,name,code) ORDER BY id) FROM role_rows),'[]'::jsonb),
 'grants','[]'::jsonb,
 'subtree',COALESCE((SELECT jsonb_agg(id ORDER BY id) FROM subtree),'[]'::jsonb),
 'can_manage_platform',EXISTS(SELECT 1 FROM organizations o JOIN tenants t ON t.id=o.tenant_id WHERE o.id=$1 AND t.id=$3 AND t.is_platform AND o.parent_id IS NULL),
 'runtime',(SELECT jsonb_build_array(runtime_mode,entry_type,entry_url,version,id) FROM runtime))
 FROM identity_row
"#
    );
    let mut tx = pool.begin().await.map_err(|_| AppError::Unavailable)?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await
        .map_err(|_| AppError::Unavailable)?;
    let value: Value = sqlx::query_scalar(&sql)
        .bind(binding.organization_id)
        .bind(binding.user_id)
        .bind(binding.tenant_id)
        .bind(binding.application_id)
        .bind(environment)
        .bind(binding.membership_id)
        .bind(binding.identity_version)
        .bind(binding.account_version)
        .bind(binding.session_id)
        .bind(platform_session)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::unauthorized("应用成员身份已在授权计算期间失效"))?;
    let mut rows: ContextRows = serde_json::from_value(value)
        .map_err(|_| AppError::Server(anyhow::anyhow!("AUTHORIZATION_SNAPSHOT_INVALID")))?;
    let evaluation = if platform_session {
        permission_evaluation::load_in_tx(
            &mut tx,
            Principal::Employee(EmployeeBinding {
                user: binding.user_id,
                tenant: binding.tenant_id,
                organization: binding.organization_id,
                member: binding.membership_id,
                identity_version: binding.identity_version,
                account_version: binding.account_version,
                session: binding.session_id,
                credential_expires: binding.expires_at,
            }),
            binding.application_id,
            capabilities,
        )
        .await?
    } else {
        // The caller already verified the canonical resource proof. Its global
        // session is not a platform session and must never enter that loader.
        permission_evaluation::load_subject_in_tx(
            &mut tx,
            saas_platform_backend::membership_relations::Target {
                tenant_id: binding.tenant_id,
                organization_id: binding.organization_id,
                membership_id: binding.membership_id,
            },
            binding.application_id,
            capabilities,
            &None,
            binding.expires_at,
        )
        .await?
    };
    rows.permissions = evaluation.allowed_functions().into_iter().collect();
    rows.menu_rows.retain(|row| {
        row["permission"].as_str().is_some_and(|code| {
            code.is_empty() || rows.permissions.iter().any(|allowed| allowed == code)
        })
    });
    rows.grants = evaluation.resource_grants(chrono::Utc::now())?;
    rows.authorization_version = evaluation.version().to_owned();
    rows.business_expires_at = Some(
        rows.business_expires_at
            .map_or(evaluation.expires_at(), |end| {
                end.min(evaluation.expires_at())
            }),
    );
    tx.commit().await.map_err(|_| AppError::Unavailable)?;
    Ok(rows)
}
