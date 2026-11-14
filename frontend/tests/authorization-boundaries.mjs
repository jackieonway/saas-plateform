import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { fileURLToPath } from 'node:url'
import test from 'node:test'
import { build } from 'esbuild'

const require = createRequire(import.meta.url)
async function compile(file) {
  const output = await build({
    entryPoints: [fileURLToPath(new URL(file, import.meta.url))],
    bundle: true, write: false, platform: 'node', format: 'cjs', packages: 'external',
    tsconfig: fileURLToPath(new URL('../tsconfig.json', import.meta.url)),
  })
  const compiled = { exports: {} }
  new Function('require', 'module', 'exports', output.outputFiles[0].text)(require, compiled, compiled.exports)
  return compiled.exports
}

const { roleMenuOptions, assertAuthorizationWritable, refreshAuthorizationViews, canMaintainDataGrants } =
  await compile('../src/lib/authorization-editor-policy.ts')
const { routePermission } = await compile('../src/lib/route-permissions.ts')

test('角色候选同时移除未授权应用和未授权菜单，不把租户候选当成组织授权', () => {
  const data = {
    canManage: true,
    applications: [{ id: 'system', authorized: true }, { id: 'stores', authorized: false }],
    menus: {
      system: [{ id: 'employees', authorized: true }, { id: 'tenant-admin', authorized: false }],
      stores: [{ id: 'store-read', authorized: true }],
    },
  }
  const options = roleMenuOptions(data)
  assert.deepEqual(options.applications.map(app => app.id), ['system'])
  assert.deepEqual(options.menus.system.map(menu => menu.id), ['employees'])
  assert.equal(options.menus.stores, undefined)
  assert.equal(data.applications.length, 2, '候选投影不修改服务端快照')
  assert.equal(data.menus.system.length, 2)
})

test('权限未加载、上限只读或缺少明确写能力时，提交前直接拒绝', () => {
  for (const data of [undefined, {}, { canManage: false }]) {
    assert.throws(() => assertAuthorizationWritable(data))
  }
  assert.throws(() => assertAuthorizationWritable({ canManage: false, readOnlyReason: '本组织权限上限由上级管理员维护' }), /由上级管理员维护/)
  assert.doesNotThrow(() => assertAuthorizationWritable({ canManage: true }))
})

test('提交授权后刷新导航、有效权限和所有关联授权候选', async () => {
  const keys = []
  await refreshAuthorizationViews({
    async invalidateQueries({ queryKey }) { keys.push(queryKey) },
  })
  for (const name of ['profile', 'permissions', 'auth-menus', 'authorizations', 'role-menu-options', 'role-menus', 'role-users', 'user-roles', 'roles']) {
    assert.ok(keys.some(key => key.length === 1 && key[0] === name), `缺少 ${name}`)
  }
})

test('普通门店即使持有数据授权写权限也只读，平台根仍须独立写权限', () => {
  const write = new Set(['system:data-grant:read', 'system:data-grant:write'])
  assert.equal(canMaintainDataGrants(false, write), false)
  assert.equal(canMaintainDataGrants(undefined, write), false)
  assert.equal(canMaintainDataGrants(true, new Set(['system:data-grant:read'])), false)
  assert.equal(canMaintainDataGrants(true, write), true)
})

test('员工与客户页面使用独立权限码，包括路径大小写与尾斜线归一化', () => {
  assert.equal(routePermission('/system/users'), 'system:user')
  assert.equal(routePermission('/SYSTEM/CUSTOMERS/'), 'system:customer')
  assert.notEqual(routePermission('/system/users'), routePermission('/system/customers'))
})
