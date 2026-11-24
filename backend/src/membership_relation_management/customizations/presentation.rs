//! CR-scoped editor discovery; never reuses business data grants or grants a role.
use super::*;

pub(super) async fn load(
    tx: &mut Transaction<'_, Postgres>,
    target: Target,
) -> Result<Value, AppError> {
    let mut value: Value = sqlx::query_scalar(include_str!("presentation.sql"))
        .bind(target.membership_id)
        .bind(target.organization_id)
        .bind(target.tenant_id)
        .fetch_one(&mut **tx)
        .await?;
    for key in [
        "departments",
        "organizationOptions",
        "positions",
        "policies",
    ] {
        if value[key].as_array().is_none_or(|items| items.len() > 1000) {
            return Err(AppError::bad_request(
                "成员收缩目录超过1000条，请缩小组织目录",
            ));
        }
    }
    if value["applications"]
        .as_array()
        .is_none_or(|items| items.len() > 64)
    {
        return Err(AppError::Unavailable);
    }
    for application in value["applications"]
        .as_array_mut()
        .ok_or(AppError::Unavailable)?
    {
        application["resources"] = if application["native"] == true {
            json!(crate::data_policies::native_resources())
        } else {
            json!([])
        };
    }
    Ok(value)
}
