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

const authorizationPolicy = await compile('../src/lib/authorization-editor-policy.ts')
const { roleMenuOptions, assertAuthorizationWritable, refreshAuthorizationViews } = authorizationPolicy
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
  for (const name of ['profile', 'permissions', 'auth-menus', 'authorizations', 'role-menu-options', 'role-menus', 'roles']) {
    assert.ok(keys.some(key => key.length === 1 && key[0] === name), `缺少 ${name}`)
  }
})

test('退役的直接数据授权不再保留前端写入口', () => {
  assert.equal(authorizationPolicy.canMaintainDataGrants, undefined)
  assert.equal(routePermission('/system/data-grants'), undefined)
})

test('员工与客户页面使用独立权限码，包括路径大小写与尾斜线归一化', () => {
  assert.equal(routePermission('/system/users'), 'system:user')
  assert.equal(routePermission('/SYSTEM/CUSTOMERS/'), 'system:customer')
  assert.notEqual(routePermission('/system/users'), routePermission('/system/customers'))
})

const { evaluateRouteAccess } = await compile('../src/lib/route-policy.ts')
const { navigationMenuTree } = await compile('../src/lib/navigation-menu-tree.ts')

test('平台接口管理的路由和侧栏共用权限规则，缺少平台上下文、权限或菜单均拒绝', () => {
  const menu = { id: 'interfaces', type: 'MENU', title: '接口管理', path: '/system/api-catalog', permission: 'system:interface', visible: true }
  const tree = [{ id: 'settings', type: 'DIR', title: '平台配置', visible: true, children: [menu] }]
  const input = {
    profile: { applications: [{ id: 'system' }], platformContext: true },
    permissions: { status: 'success', data: { permissions: ['system:interface'] } },
    applicationMenus: [{ applicationId: 'system', status: 'success', data: tree }],
  }
  assert.equal(routePermission('/SYSTEM/API-CATALOG/'), 'system:interface')
  assert.equal(evaluateRouteAccess({ ...input, pathname: menu.path }).status, 'allowed')
  assert.equal(navigationMenuTree(tree, input)[0].children[0].id, menu.id)
  for (const denied of [
    { ...input, profile: { ...input.profile, platformContext: false } },
    { ...input, permissions: { status: 'success', data: { permissions: [] } } },
    { ...input, applicationMenus: [{ ...input.applicationMenus[0], data: [] }] },
  ]) {
    assert.equal(evaluateRouteAccess({ ...denied, pathname: menu.path }).status, 'denied')
    assert.deepEqual(navigationMenuTree(tree, denied), [])
  }
})
