import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { fileURLToPath } from 'node:url'
import test from 'node:test'
import { build } from 'esbuild'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { MemoryRouter } from 'react-router-dom'
import { TooltipProvider } from '@radix-ui/react-tooltip'

async function compile(file, doubles = {}) {
  const output = await build({
    entryPoints: [fileURLToPath(new URL(file, import.meta.url))],
    bundle: true, write: false, platform: 'node', format: 'cjs', packages: 'external',
    tsconfig: fileURLToPath(new URL('../tsconfig.json', import.meta.url)),
    plugins: [{ name: 'customer-navigation-fixture', setup(builder) {
      builder.onResolve({ filter: /.*/ }, args => Object.hasOwn(doubles, args.path)
        ? { path: args.path, namespace: 'fixture' } : undefined)
      builder.onLoad({ filter: /.*/, namespace: 'fixture' }, args => ({
        loader: 'js', contents: doubles[args.path], resolveDir: fileURLToPath(new URL('../', import.meta.url)),
      }))
    } }],
  })
  const compiled = { exports: {} }
  new Function('require', 'module', 'exports', output.outputFiles[0].text)(createRequire(import.meta.url), compiled, compiled.exports)
  return compiled.exports
}

const { evaluateRouteAccess, collectAuthorizedPaths } = await compile('../src/lib/route-policy.ts')
const { AppSidebar } = await compile('../src/components/layout/AppSidebar.tsx', {
  '@/hooks/use-application-navigation': `export const useApplicationNavigation = () => ({
    navigateTo() {}, policyInput: globalThis.__customerNavigation,
    access: path => globalThis.__customerNavigationAccess(path),
  });`,
  '@/lib/application-navigation': 'export const invalidateApplicationSelection = () => {};',
})
const { default: CustomersPage } = await compile('../src/pages/system/customers/CustomersPage.tsx', {
  '@/stores/auth': 'export const useAuthStore = selector => selector({ contextKey: "customer-context" });',
  '../users/UsersPage': `import { createElement } from 'react';
    export const MemberManagementPage = props => createElement('main', { 'data-member-type': props.memberType }, '客户成员维护');`,
})

const app = { id: 'system-app', code: 'system', name: '系统管理', icon: 'LayoutGrid' }
const customerMenu = {
  id: 'customers', type: 'MENU', title: '客户管理', path: '/system/customers',
  permission: 'system:customer', visible: true, children: [],
}
const employeeMenu = {
  id: 'employees', type: 'MENU', title: '员工管理', path: '/system/users',
  permission: 'system:user', visible: true, children: [],
}
const menus = [{ id: 'users-roles', type: 'DIRECTORY', title: '用户与角色', visible: true, children: [employeeMenu, customerMenu] }]

function authorization(permissions, grantedMenus = menus) {
  return {
    profile: { applications: [app], platformContext: true },
    switching: false,
    permissions: { status: 'success', data: { permissions } },
    applicationMenus: [{ applicationId: app.id, status: 'success', data: grantedMenus }],
  }
}

function sidebar(input) {
  globalThis.__customerNavigation = input
  globalThis.__customerNavigationAccess = pathname => evaluateRouteAccess({ ...input, pathname })
  return renderToStaticMarkup(createElement(MemoryRouter, { initialEntries: ['/dashboard'] },
    createElement(TooltipProvider, null, createElement(AppSidebar, {
      app, menus, isLoading: false, isError: false, onRetry() {}, userDisplayName: '平台管理员',
    }))))
}

test('客户独立权限和菜单均存在时，实际侧栏及路由入口都可用', () => {
  const input = authorization(['system:user', 'system:customer'])
  assert.equal(evaluateRouteAccess({ ...input, pathname: '/system/customers' }).status, 'allowed')
  assert.ok(collectAuthorizedPaths(input).has('/system/customers'))
  assert.match(sidebar(input), /客户管理/)
  assert.match(sidebar(input), /员工管理/)
})

test('客户管理权限独立于员工权限，客户管理员仍可见客户侧栏', () => {
  const input = authorization(['system:customer'])
  assert.match(sidebar(input), /客户管理/)
  assert.doesNotMatch(sidebar(input), /员工管理/)
  assert.equal(evaluateRouteAccess({ ...input, pathname: '/system/users' }).status, 'denied')
})

test('旧员工权限不能代替客户权限，缺少客户菜单也不展示入口', () => {
  const employeeOnly = authorization(['system:user'])
  assert.doesNotMatch(sidebar(employeeOnly), /客户管理/)
  assert.equal(evaluateRouteAccess({ ...employeeOnly, pathname: '/system/customers' }).status, 'denied')
  const noCustomerMenu = authorization(['system:customer'], [employeeMenu])
  assert.equal(evaluateRouteAccess({ ...noCustomerMenu, pathname: '/system/customers' }).status, 'denied')
  assert.doesNotMatch(sidebar(noCustomerMenu), /客户管理/)
})

test('客户页面实际装配客户成员维护页', () => {
  const markup = renderToStaticMarkup(createElement(CustomersPage))
  assert.match(markup, /data-member-type="CUSTOMER"/)
  assert.match(markup, /客户成员维护/)
})
