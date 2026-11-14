import assert from "node:assert/strict"
import { fileURLToPath } from "node:url"
import test from "node:test"
import { build } from "esbuild"

const output = await build({
  entryPoints: [fileURLToPath(new URL("../src/lib/organization-rules.ts", import.meta.url))],
  bundle: true,
  write: false,
  platform: "node",
  format: "esm",
})
const {
  allowedChildOrganizationTypes,
  allowedOrganizationTypes,
  canAddChildOrganization,
  editableOrganizationTypes,
} = await import(`data:text/javascript;base64,${Buffer.from(output.outputFiles[0].text).toString("base64")}`)

test("根组织仅允许公司、政府、事业单位或其他，不把门店作为租户根节点", () => {
  assert.deepEqual(allowedOrganizationTypes(null), ["COMPANY", "GOVERNMENT", "PUBLIC_INSTITUTION", "OTHER"])
})

test("商业组织树允许子公司递归，分公司只能新增门店，门店和其他组织为叶节点", () => {
  assert.deepEqual(allowedChildOrganizationTypes("COMPANY"), ["SUBSIDIARY", "BRANCH", "STORE"])
  assert.deepEqual(allowedChildOrganizationTypes("SUBSIDIARY"), ["SUBSIDIARY", "BRANCH", "STORE"])
  assert.deepEqual(allowedOrganizationTypes("BRANCH"), ["STORE"])
  for (const leaf of ["STORE", "OTHER"]) {
    assert.deepEqual(allowedChildOrganizationTypes(leaf), [])
    assert.equal(canAddChildOrganization(leaf), false)
  }
  assert.equal(canAddChildOrganization("BRANCH"), true)
})

test("政府和事业单位保持各自上下级规则，不能混入商业组织", () => {
  assert.deepEqual(allowedChildOrganizationTypes("GOVERNMENT"), ["GOVERNMENT", "PUBLIC_INSTITUTION"])
  assert.deepEqual(allowedChildOrganizationTypes("PUBLIC_INSTITUTION"), ["PUBLIC_INSTITUTION"])
})

test("普通编辑禁止门店与非门店互转，并检查已有子组织与候选类型的兼容性", () => {
  assert.deepEqual(editableOrganizationTypes("STORE", "COMPANY", []), ["STORE"])
  assert.deepEqual(editableOrganizationTypes("BRANCH", "COMPANY", ["STORE"]), ["BRANCH", "SUBSIDIARY"])
  assert.deepEqual(editableOrganizationTypes("SUBSIDIARY", "COMPANY", ["BRANCH"]), ["SUBSIDIARY"])
  assert.deepEqual(editableOrganizationTypes("COMPANY", null, ["SUBSIDIARY"]), ["COMPANY"])
  assert.deepEqual(editableOrganizationTypes("PUBLIC_INSTITUTION", "GOVERNMENT", ["PUBLIC_INSTITUTION"]), ["PUBLIC_INSTITUTION", "GOVERNMENT"])
})

test("存量不合法组合可保留类型维护资料，但不新增不合法转换选项", () => {
  assert.deepEqual(editableOrganizationTypes("COMPANY", "STORE", []), ["COMPANY"])
  assert.deepEqual(editableOrganizationTypes("STORE", "STORE", ["COMPANY"]), ["STORE"])
})
