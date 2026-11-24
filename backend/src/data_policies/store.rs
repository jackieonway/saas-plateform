use super::*;
pub(super) async fn begin(pool: &sqlx::PgPool) -> Result<Transaction<'_, Postgres>, AppError> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET LOCAL lock_timeout='3s'")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SELECT lock_member_relation_writes()")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}
pub(super) async fn organization(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    position: bool,
) -> Result<Uuid, AppError> {
    let query = if position {
        "SELECT organization_id FROM positions WHERE id=$1"
    } else {
        "SELECT organization_id FROM data_policies WHERE id=$1"
    };
    sqlx::query_scalar(query)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| AppError::not_found("策略或岗位不存在"))
}
pub(crate) async fn snapshot(
    tx: &mut Transaction<'_, Postgres>,
    org: Uuid,
) -> Result<Value, AppError> {
    // Bounded aggregate is the optimistic lock target. Refuse oversize rather than truncate.
    let size: i64 =
        sqlx::query_scalar("SELECT count(*) FROM data_policies WHERE organization_id=$1")
            .bind(org)
            .fetch_one(&mut **tx)
            .await?;
    if size > 128 {
        return Err(AppError::bad_request("组织策略超过管理聚合上限128"));
    }
    let value:Value=sqlx::query_scalar("SELECT jsonb_build_object('policies',COALESCE((SELECT jsonb_agg(to_jsonb(p) || jsonb_build_object('published_name',r.name) ORDER BY p.id) FROM data_policies p LEFT JOIN data_policy_revisions r ON r.policy_id=p.id AND r.version=p.published_version WHERE p.organization_id=$1),'[]'::jsonb),'links',COALESCE((SELECT jsonb_agg(to_jsonb(l) ORDER BY l.position_id,l.policy_id) FROM position_data_policies l WHERE organization_id=$1),'[]'::jsonb),'positions',COALESCE((SELECT jsonb_agg(to_jsonb(p) ORDER BY p.id) FROM positions p WHERE organization_id=$1),'[]'::jsonb),'organizations',COALESCE((SELECT jsonb_agg(to_jsonb(o) ORDER BY o.id) FROM organizations o WHERE o.tenant_id=(SELECT tenant_id FROM organizations WHERE id=$1)),'[]'::jsonb),'departments',COALESCE((SELECT jsonb_agg(to_jsonb(d) ORDER BY d.id) FROM departments d WHERE organization_id=$1),'[]'::jsonb),'applications',COALESCE((SELECT jsonb_agg(jsonb_build_object('id',id,'code',code,'status',status) ORDER BY id) FROM applications),'[]'::jsonb))").bind(org).fetch_one(&mut **tx).await?;
    if value.to_string().len() > 1024 * 1024 {
        return Err(AppError::bad_request("策略聚合超过1MiB，请缩小目录"));
    }
    Ok(value)
}
pub(super) fn version(snapshot: &Value, auth: &Value) -> String {
    hash::sha256_hex(&json!({"schema":1,"snapshot":snapshot,"authority":auth}).to_string())
}
pub(super) async fn rules(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    published: bool,
) -> Result<(Uuid, Uuid, Vec<Rule>), AppError> {
    let (org,app,draft,version):(Uuid,Uuid,Value,Option<i64>)=sqlx::query_as("SELECT organization_id,application_id,draft,published_version FROM data_policies WHERE id=$1").bind(id).fetch_optional(&mut **tx).await?.ok_or_else(||AppError::not_found("策略不存在"))?;
    let raw = if published {
        if let Some(v) = version {
            sqlx::query_scalar::<_,Value>("SELECT COALESCE(jsonb_agg(jsonb_build_object('resource',resource,'action',action,'allow',allow) ORDER BY resource,action),'[]'::jsonb) FROM data_policy_rules WHERE policy_id=$1 AND version=$2").bind(id).bind(v).fetch_one(&mut **tx).await?
        } else {
            return Err(AppError::bad_request("岗位不能引用未发布策略"));
        }
    } else {
        draft
    };
    Ok((org, app, serde_json::from_value(raw).map_err(bad)?))
}
async fn links_compatible(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    org: Uuid,
    ids: &[Uuid],
    replacement: Option<(Uuid, Uuid, &[Rule])>,
) -> Result<(), AppError> {
    if ids.len() > 128 {
        return Err(AppError::bad_request("岗位最多关联128个策略"));
    }
    let mut unique = std::collections::HashSet::new();
    let mut scopes = std::collections::BTreeMap::new();
    for id in ids {
        if !crate::util::uuid7::is_uuid_v7(*id) || !unique.insert(*id) {
            return Err(AppError::bad_request("重复或无效策略ID"));
        }
        let (owner, app, rules) =
            if let Some((_, app, rules)) = replacement.filter(|(policy, _, _)| policy == id) {
                (org, app, rules.to_vec())
            } else {
                rules(tx, *id, true).await?
            };
        if owner != org {
            return Err(AppError::bad_request("岗位与策略必须同组织"));
        }
        checked_rules(state, tx, org, app, &rules, true).await?;
        let native: bool = sqlx::query_scalar("SELECT code='system' FROM applications WHERE id=$1")
            .bind(app)
            .fetch_one(&mut **tx)
            .await?;
        if !native {
            for r in rules {
                let Some(scope) = resource_rule_scope(state, app, &r)? else {
                    continue;
                };
                let key = (app, r.resource, r.action);
                let merged = merge_organization_scopes(scopes.get(&key).copied(), scope)?;
                scopes.insert(key, merged);
            }
        }
    }
    // Check the normalized result, not an unsafe union of expanded IDs or a
    // list of duplicate grants left for a fixed consumer to interpret.
    for ((app, resource, action), scope) in scopes {
        if state
            .config
            .data_grant_policy
            .organization_policy_scope(app, &resource, &action, scope)
            .is_none()
        {
            return Err(AppError::conflict("岗位策略组合无法证明消费者等价"));
        }
    }
    Ok(())
}
pub(super) async fn validate_body(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    org: Uuid,
    body: &Body,
) -> Result<(), AppError> {
    match body {
        Body::Create(c) => {
            if !crate::util::uuid7::is_uuid_v7(c.organization_id)
                || !crate::util::uuid7::is_uuid_v7(c.application_id)
            {
                return Err(AppError::bad_request("创建目标须为UUIDv7"));
            }
            metadata(&c.name, &c.code)?;
            checked_rules(state, tx, org, c.application_id, &c.rules, false).await?;
            let count: i64 =
                sqlx::query_scalar("SELECT count(*) FROM data_policies WHERE organization_id=$1")
                    .bind(org)
                    .fetch_one(&mut **tx)
                    .await?;
            if count >= 128 {
                return Err(AppError::bad_request("组织策略最多128个"));
            }
        }
        Body::Draft(d) => {
            metadata(&d.name, &d.code)?;
            let (_, app, _) = rules(tx, id, false).await?;
            checked_rules(state, tx, org, app, &d.rules, false).await?;
        }
        Body::Publish(p) => {
            let version: i64 =
                sqlx::query_scalar("SELECT draft_version FROM data_policies WHERE id=$1")
                    .bind(id)
                    .fetch_one(&mut **tx)
                    .await?;
            if version != p.draft_version {
                return Err(AppError::conflict("草稿版本已变化"));
            }
            let (_, app, rules) = rules(tx, id, false).await?;
            checked_rules(state, tx, org, app, &rules, true).await?;
            // A newly published revision must also compose with every existing position reference.
            let positions:Vec<Uuid>=sqlx::query_scalar("SELECT position_id FROM position_data_policies WHERE policy_id=$1 ORDER BY position_id LIMIT 129").bind(id).fetch_all(&mut **tx).await?;
            if positions.len() > 128 {
                return Err(AppError::bad_request("发布引用超过受控上限128"));
            }
            for position in positions {
                let ids: Vec<Uuid> = sqlx::query_scalar(
                    "SELECT policy_id FROM position_data_policies WHERE position_id=$1 ORDER BY policy_id",
                ).bind(position).fetch_all(&mut **tx).await?;
                links_compatible(state, tx, org, &ids, Some((id, app, &rules))).await?;
            }
        }
        Body::Status(s) => {
            if !matches!(s.status.as_str(), "ENABLED" | "DISABLED") {
                return Err(AppError::bad_request("未知策略状态"));
            }
            if s.status == "ENABLED" {
                let (_, app, rules) = rules(tx, id, true).await?;
                checked_rules(state, tx, org, app, &rules, true).await?;
                let positions: Vec<Uuid> = sqlx::query_scalar(
                    "SELECT position_id FROM position_data_policies WHERE policy_id=$1 LIMIT 129",
                )
                .bind(id)
                .fetch_all(&mut **tx)
                .await?;
                if positions.len() > 128 {
                    return Err(AppError::bad_request("启用引用超过上限"));
                }
                for pos in positions {
                    let ids: Vec<Uuid> = sqlx::query_scalar(
                        "SELECT policy_id FROM position_data_policies WHERE position_id=$1",
                    )
                    .bind(pos)
                    .fetch_all(&mut **tx)
                    .await?;
                    links_compatible(state, tx, org, &ids, None).await?;
                }
            }
        }
        Body::Links(l) => {
            links_compatible(state, tx, org, &l.policy_ids, None).await?;
        }
    }
    Ok(())
}
fn metadata(name: &str, code: &str) -> Result<(), AppError> {
    if name.trim().is_empty()
        || name.chars().count() > 100
        || name.chars().any(char::is_control)
        || code.is_empty()
        || code.len() > 100
        || !code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(AppError::bad_request("策略名称或编码不合法"));
    }
    Ok(())
}
pub(super) async fn apply(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    org: Uuid,
    body: &Body,
) -> Result<Uuid, AppError> {
    match body {
        Body::Create(c) => {
            let id = Uuid::now_v7();
            sqlx::query("INSERT INTO data_policies(id,organization_id,application_id,name,code,draft) VALUES($1,$2,$3,$4,$5,$6)").bind(id).bind(org).bind(c.application_id).bind(&c.name).bind(&c.code).bind(json!(c.rules)).execute(&mut **tx).await.map_err(db_error)?;
            return Ok(id);
        }
        Body::Draft(d) => {
            sqlx::query("UPDATE data_policies SET name=$2,code=$3,draft=$4,draft_version=draft_version+1,revision=revision+1 WHERE id=$1").bind(id).bind(&d.name).bind(&d.code).bind(json!(d.rules)).execute(&mut **tx).await.map_err(db_error)?;
        }
        Body::Publish(p) => {
            let version: i64 = sqlx::query_scalar(
                "SELECT COALESCE(max(version),0)+1 FROM data_policy_revisions WHERE policy_id=$1",
            )
            .bind(id)
            .fetch_one(&mut **tx)
            .await?;
            sqlx::query("INSERT INTO data_policy_revisions(policy_id,version,name,code) SELECT id,$2,name,code FROM data_policies WHERE id=$1 AND draft_version=$3").bind(id).bind(version).bind(p.draft_version).execute(&mut **tx).await?;
            let (_, _, rules) = rules(tx, id, false).await?;
            for rule in rules {
                sqlx::query("INSERT INTO data_policy_rules(policy_id,version,resource,action,allow) VALUES($1,$2,$3,$4,$5)").bind(id).bind(version).bind(rule.resource).bind(rule.action).bind(json!(rule.allow)).execute(&mut **tx).await?;
            }
            sqlx::query(
                "UPDATE data_policies SET published_version=$2,revision=revision+1 WHERE id=$1",
            )
            .bind(id)
            .bind(version)
            .execute(&mut **tx)
            .await?;
        }
        Body::Status(s) => {
            sqlx::query("UPDATE data_policies SET status=$2,revision=revision+1 WHERE id=$1")
                .bind(id)
                .bind(&s.status)
                .execute(&mut **tx)
                .await?;
        }
        Body::Links(l) => {
            let old: Vec<Uuid> = sqlx::query_scalar(
                "SELECT policy_id FROM position_data_policies WHERE position_id=$1",
            )
            .bind(id)
            .fetch_all(&mut **tx)
            .await?;
            sqlx::query("DELETE FROM position_data_policies WHERE position_id=$1")
                .bind(id)
                .execute(&mut **tx)
                .await?;
            for policy in &l.policy_ids {
                sqlx::query("INSERT INTO position_data_policies(position_id,policy_id,organization_id) VALUES($1,$2,$3)").bind(id).bind(policy).bind(org).execute(&mut **tx).await?;
            }
            sqlx::query(
                "UPDATE data_policies SET revision=revision+1 WHERE id=ANY($1) OR id=ANY($2)",
            )
            .bind(old)
            .bind(&l.policy_ids)
            .execute(&mut **tx)
            .await?;
        }
    }
    Ok(id)
}
fn db_error(error: sqlx::Error) -> AppError {
    match error.as_database_error().and_then(|e| e.code()).as_deref() {
        Some("23505") => AppError::conflict("策略编码重复"),
        _ => error.into(),
    }
}
pub(super) async fn impact(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    position: bool,
) -> Result<Value, AppError> {
    let positions: Vec<Uuid> = if position {
        vec![id]
    } else {
        sqlx::query_scalar("SELECT position_id FROM position_data_policies WHERE policy_id=$1 ORDER BY position_id LIMIT 129").bind(id).fetch_all(&mut **tx).await?
    };
    if positions.len() > 128 {
        return Err(AppError::bad_request("引用超过受控上限"));
    }
    let affected:i64=sqlx::query_scalar("SELECT count(*) FROM (SELECT DISTINCT membership_id FROM membership_position_assignments WHERE position_id=ANY($1) LIMIT 10001) a").bind(&positions).fetch_one(&mut **tx).await?;
    let names: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id,name FROM positions WHERE id=ANY($1) ORDER BY name,id")
            .bind(&positions)
            .fetch_all(&mut **tx)
            .await?;
    Ok(
        json!({"positionIds":positions,"positions":names.into_iter().map(|(id,name)|json!({"id":id,"name":name})).collect::<Vec<_>>(),"memberCount":affected.min(10000),"memberCountTruncated":affected>10000}),
    )
}
