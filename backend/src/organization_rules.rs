//! 组织树的业务类型约束，创建和类型变更共用同一规则。

pub(crate) fn allowed_children(parent_type: &str) -> &'static [&'static str] {
    match parent_type {
        "COMPANY" | "SUBSIDIARY" => &["SUBSIDIARY", "BRANCH", "STORE"],
        "BRANCH" => &["STORE"],
        "GOVERNMENT" => &["GOVERNMENT", "PUBLIC_INSTITUTION"],
        "PUBLIC_INSTITUTION" => &["PUBLIC_INSTITUTION"],
        _ => &[],
    }
}

pub(crate) fn validate_parent_child(
    parent_type: Option<&str>,
    child_type: &str,
) -> Result<(), &'static str> {
    let allowed = parent_type.map(allowed_children).unwrap_or(&[
        "COMPANY",
        "GOVERNMENT",
        "PUBLIC_INSTITUTION",
        "OTHER",
    ]);
    if allowed.contains(&child_type) {
        Ok(())
    } else if parent_type.is_none() {
        Err("根组织仅支持公司、政府、事业单位或其他；独立门店请在公司根组织下创建")
    } else {
        Err("该父组织不支持所选子组织类型；门店和其他组织不能创建子组织")
    }
}

pub(crate) fn validate_type_change(
    current_type: &str,
    next_type: &str,
    parent_type: Option<&str>,
    child_types: &[String],
) -> Result<(), &'static str> {
    // 保留存量组织的普通资料维护；只有实际变更类型才校验整段关系。
    if current_type == next_type {
        return Ok(());
    }
    if (current_type == "STORE") != (next_type == "STORE") {
        return Err(
            "普通编辑不允许门店与其他组织类型互转；请创建新组织并通过业务归档流程处理原组织",
        );
    }
    validate_parent_child(parent_type, next_type)?;
    if child_types
        .iter()
        .any(|child| validate_parent_child(Some(next_type), child).is_err())
    {
        return Err("所选组织类型与现有子组织不兼容，请先处理组织层级");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn organization_hierarchy_enforces_business_boundaries() {
        for root in ["COMPANY", "GOVERNMENT", "PUBLIC_INSTITUTION", "OTHER"] {
            assert!(validate_parent_child(None, root).is_ok());
        }
        for root in ["SUBSIDIARY", "BRANCH", "STORE"] {
            assert!(validate_parent_child(None, root).is_err());
        }
        for parent in ["COMPANY", "SUBSIDIARY"] {
            for child in ["SUBSIDIARY", "BRANCH", "STORE"] {
                assert!(validate_parent_child(Some(parent), child).is_ok());
            }
            assert!(validate_parent_child(Some(parent), "COMPANY").is_err());
        }
        assert!(validate_parent_child(Some("BRANCH"), "STORE").is_ok());
        assert!(validate_parent_child(Some("BRANCH"), "SUBSIDIARY").is_err());
        for leaf in ["STORE", "OTHER"] {
            for child in ["STORE", "COMPANY", "OTHER"] {
                assert!(validate_parent_child(Some(leaf), child).is_err());
            }
        }
        assert!(validate_parent_child(Some("GOVERNMENT"), "PUBLIC_INSTITUTION").is_ok());
        assert!(validate_parent_child(Some("PUBLIC_INSTITUTION"), "GOVERNMENT").is_err());
    }

    #[test]
    fn type_changes_preserve_store_identity_and_existing_children() {
        assert!(validate_type_change("STORE", "BRANCH", Some("COMPANY"), &[]).is_err());
        assert!(validate_type_change("BRANCH", "STORE", Some("COMPANY"), &[]).is_err());
        assert!(validate_type_change(
            "SUBSIDIARY",
            "BRANCH",
            Some("COMPANY"),
            &["SUBSIDIARY".into()]
        )
        .is_err());
        assert!(
            validate_type_change("SUBSIDIARY", "BRANCH", Some("COMPANY"), &["STORE".into()])
                .is_ok()
        );
        assert!(validate_type_change("SUBSIDIARY", "GOVERNMENT", Some("COMPANY"), &[]).is_err());
        assert!(validate_type_change("COMPANY", "BRANCH", None, &[]).is_err());
        assert!(validate_type_change("STORE", "STORE", Some("STORE"), &["STORE".into()]).is_ok());
    }
}
