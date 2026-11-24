use super::{
    model::{Configuration, Function, Restriction},
    store as shared,
};
use crate::error::AppError;
use serde_json::{json, Value};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

pub(super) async fn load(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
) -> Result<(i64, Configuration), AppError> {
    let revision =
        sqlx::query_scalar("SELECT revision FROM membership_customizations WHERE membership_id=$1")
            .bind(id)
            .fetch_optional(&mut **tx)
            .await?
            .unwrap_or(0);
    let function_exclusions = sqlx::query_as::<_, (Uuid,Uuid)>("SELECT application_id,permission_id FROM membership_function_exclusions WHERE membership_id=$1 ORDER BY application_id,permission_id").bind(id).fetch_all(&mut **tx).await?.into_iter().map(|(application_id,permission_id)| Function {application_id,permission_id}).collect();
    let data_restrictions = sqlx::query_as("SELECT application_id,resource,action,disabled,retain,exclude FROM membership_data_restrictions WHERE membership_id=$1 ORDER BY application_id,resource,action").bind(id).fetch_all(&mut **tx).await?;
    Ok((
        revision,
        Configuration {
            function_exclusions,
            data_restrictions,
        },
    ))
}

pub(super) async fn replace(
    tx: &mut Transaction<'_, Postgres>,
    target: &shared::Member,
    after: &Configuration,
) -> Result<i64, AppError> {
    let id = target.target.membership_id;
    let revision = sqlx::query_scalar("INSERT INTO membership_customizations(membership_id,organization_id,revision) VALUES($1,$2,1) ON CONFLICT(membership_id) DO UPDATE SET revision=membership_customizations.revision+1 RETURNING revision").bind(id).bind(target.target.organization_id).fetch_one(&mut **tx).await?;
    sqlx::query("DELETE FROM membership_function_exclusions WHERE membership_id=$1")
        .bind(id)
        .execute(&mut **tx)
        .await?;
    sqlx::query("DELETE FROM membership_data_restrictions WHERE membership_id=$1")
        .bind(id)
        .execute(&mut **tx)
        .await?;
    for f in &after.function_exclusions {
        sqlx::query("INSERT INTO membership_function_exclusions VALUES($1,$2,$3)")
            .bind(id)
            .bind(f.application_id)
            .bind(f.permission_id)
            .execute(&mut **tx)
            .await?;
    }
    for r in &after.data_restrictions {
        sqlx::query("INSERT INTO membership_data_restrictions VALUES($1,$2,$3,$4,$5,$6,$7)")
            .bind(id)
            .bind(r.application_id)
            .bind(&r.resource)
            .bind(&r.action)
            .bind(r.disabled)
            .bind(r.retain.as_ref().map(sqlx::types::Json))
            .bind(r.exclude.as_ref().map(sqlx::types::Json))
            .execute(&mut **tx)
            .await?;
    }
    Ok(revision)
}

pub(super) async fn validate(
    tx: &mut Transaction<'_, Postgres>,
    state: &crate::state::AppState,
    org: Uuid,
    before: &Configuration,
    after: &Configuration,
) -> Result<(), AppError> {
    for f in &after.function_exclusions {
        if before.function_exclusions.contains(f) {
            continue;
        }
        let registered: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM application_permissions p JOIN applications a ON a.id=p.application_id WHERE p.id=$1 AND p.application_id=$2 AND p.status='ENABLED' AND a.status='ENABLED' AND EXISTS(SELECT 1 FROM organization_applications WHERE organization_id=$3 AND application_id=a.id))").bind(f.permission_id).bind(f.application_id).bind(org).fetch_one(&mut **tx).await?;
        if !registered {
            return Err(AppError::bad_request(
                "逻辑功能不在目标组织应用目录内或已退役",
            ));
        }
    }
    for r in &after.data_restrictions {
        // Keep exact dormant entries even after an object or capability disappears.
        if before.data_restrictions.contains(r) {
            continue;
        }
        let native: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM applications WHERE id=$1 AND code='system' AND status='ENABLED')").bind(r.application_id).fetch_one(&mut **tx).await?;
        if !native {
            return Err(AppError::bad_request("此应用未开放个人数据收缩"));
        }
        for allow in r.retain.iter().chain(&r.exclude) {
            crate::data_policies::checked_rules(
                state,
                tx,
                org,
                r.application_id,
                &[crate::data_policies::model::Rule {
                    resource: r.resource.clone(),
                    action: r.action.clone(),
                    allow: allow.clone(),
                }],
                false,
            )
            .await?;
        }
    }
    Ok(())
}

pub(super) async fn source_status(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    config: &Configuration,
) -> Result<Value, AppError> {
    let functions: Vec<Value> = sqlx::query_scalar(r#"
        SELECT jsonb_build_object('applicationId',f.application_id,'permissionId',f.permission_id,
          'retired',p.status='RETIRED','dormant',NOT EXISTS (
            SELECT 1 FROM membership_roles mr JOIN roles r ON r.id=mr.role_id
            JOIN role_menus rm ON rm.role_id=r.id JOIN menus m ON m.id=rm.menu_id
            WHERE mr.membership_id=$1 AND mr.status='ENABLED' AND r.status='ENABLED'
              AND mr.valid_from<=statement_timestamp() AND (mr.valid_until IS NULL OR mr.valid_until>statement_timestamp())
              AND m.application_id=f.application_id AND m.permission=p.code AND p.status='ENABLED'))
        FROM membership_function_exclusions f JOIN application_permissions p ON p.id=f.permission_id
        WHERE f.membership_id=$1 ORDER BY f.application_id,f.permission_id
    "#).bind(id).fetch_all(&mut **tx).await?;
    let mut restrictions = Vec::with_capacity(config.data_restrictions.len());
    for Restriction {
        application_id,
        resource,
        action,
        ..
    } in &config.data_restrictions
    {
        let present:bool=sqlx::query_scalar(r#"
            SELECT EXISTS(SELECT 1 FROM membership_position_assignments a JOIN positions p ON p.id=a.position_id
             JOIN position_data_policies l ON l.position_id=p.id JOIN data_policies d ON d.id=l.policy_id
             JOIN data_policy_rules r ON r.policy_id=d.id AND r.version=d.published_version
             WHERE a.membership_id=$1 AND a.status='ENABLED' AND p.status='ENABLED' AND d.status='ENABLED'
             AND a.valid_from<=statement_timestamp() AND (a.valid_until IS NULL OR a.valid_until>statement_timestamp())
             AND (a.department_id IS NULL OR department_chain_enabled(a.department_id))
             AND d.application_id=$2 AND r.resource=$3 AND r.action=$4 AND r.allow->'anyOf'<>'[]'::jsonb)
        "#).bind(id).bind(application_id).bind(resource).bind(action).fetch_one(&mut **tx).await?;
        restrictions.push(json!({"applicationId":application_id,"resource":resource,"action":action,"dormant":!present}));
    }
    Ok(
        json!({"basis":"CANDIDATE_SOURCES","functionExclusions":functions,"dataRestrictions":restrictions}),
    )
}
