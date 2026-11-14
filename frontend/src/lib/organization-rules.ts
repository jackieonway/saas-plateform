import type { OrganizationType } from "./entity-types"

export const rootOrganizationTypes: readonly OrganizationType[] = ["COMPANY", "GOVERNMENT", "PUBLIC_INSTITUTION", "OTHER"]

const childTypes: Record<OrganizationType, readonly OrganizationType[]> = {
  COMPANY: ["SUBSIDIARY", "BRANCH", "STORE"],
  SUBSIDIARY: ["SUBSIDIARY", "BRANCH", "STORE"],
  BRANCH: ["STORE"],
  STORE: [],
  GOVERNMENT: ["GOVERNMENT", "PUBLIC_INSTITUTION"],
  PUBLIC_INSTITUTION: ["PUBLIC_INSTITUTION"],
  OTHER: [],
}

export function allowedChildOrganizationTypes(parentType: OrganizationType): readonly OrganizationType[] {
  return childTypes[parentType]
}

export function allowedOrganizationTypes(parentType: OrganizationType | null): readonly OrganizationType[] {
  return parentType === null ? rootOrganizationTypes : allowedChildOrganizationTypes(parentType)
}

export function canAddChildOrganization(parentType: OrganizationType): boolean {
  return allowedChildOrganizationTypes(parentType).length > 0
}

/** 保留原类型以便维护存量组织资料；类型转换必须兼容父组织及已有子组织。 */
export function editableOrganizationTypes(
  currentType: OrganizationType,
  parentType: OrganizationType | null,
  existingChildTypes: readonly OrganizationType[],
): readonly OrganizationType[] {
  if (currentType === "STORE") return ["STORE"]
  const alternatives = allowedOrganizationTypes(parentType).filter(candidate =>
    candidate !== currentType && candidate !== "STORE"
    && existingChildTypes.every(child => allowedChildOrganizationTypes(candidate).includes(child)),
  )
  return [currentType, ...alternatives]
}
