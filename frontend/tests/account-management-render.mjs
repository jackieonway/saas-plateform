import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { fileURLToPath } from 'node:url'
import test from 'node:test'
import { build } from 'esbuild'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'

const doubles = {
  '@tanstack/react-query': `
    export const useQuery = options => globalThis.__accountView.query(options.queryKey);
    export const useQueries = options => options.queries.map(query => globalThis.__accountView.query(query.queryKey));
    export const useMutation = () => ({ isPending: false, mutate() {} });
    export const useQueryClient = () => ({ invalidateQueries() {} });`,
  '@/stores/auth': 'export const useAuthStore = selector => selector(globalThis.__accountView.store);',
  '@/hooks/use-synced-keyword': 'export const useSyncedKeyword = () => ["", () => {}];',
  '@/hooks/use-page-recovery': 'export const usePageRecovery = () => {};',
  '@/lib/api': 'export const asArray = value => value; export const asPage = value => value;',
  './MemberCustomizationsDialog': 'export const MemberCustomizationsDialog = () => null;',
  './EmployeeRelationsDialog': 'export const EmployeeRelationsDialog = () => null;',
  './MembershipDirectory': 'export const MembershipDirectory = () => null;',
}
for (const name of ['users', 'roles', 'tenants', 'organizations', 'departments', 'memberships', 'positions']) {
  doubles[`@/api/${name}`] = `export const ${name}Api = {};`
}
const output = await build({
  entryPoints: [fileURLToPath(new URL('../src/pages/system/users/UsersPage.tsx', import.meta.url))],
  bundle: true, write: false, platform: 'node', format: 'cjs', packages: 'external',
  tsconfig: fileURLToPath(new URL('../tsconfig.json', import.meta.url)),
  plugins: [{ name: 'account-management-render-fixture', setup(builder) {
    builder.onResolve({ filter: /.*/ }, args => Object.hasOwn(doubles, args.path)
      ? { path: args.path, namespace: 'fixture' } : undefined)
    builder.onLoad({ filter: /.*/, namespace: 'fixture' }, args => ({ loader: 'js', contents: doubles[args.path] }))
  } }],
})
const compiled = { exports: {} }
new Function('require', 'module', 'exports', output.outputFiles[0].text)(createRequire(import.meta.url), compiled, compiled.exports)
const { MemberManagementPage, UserDirectory } = compiled.exports

const userId = '019a0000-0000-7000-8000-000000000003'
const currentUserId = '019a0000-0000-7000-8000-000000000004'
const account = {
  id: userId, username: 'store.staff', realName: '张小明', phone: '13800000001',
  email: 'staff@example.test', status: 'ENABLED', gender: 'UNKNOWN', lastLoginAt: null,
  memberships: [], roleCount: 0,
}
const defaultCapabilities = {
  lifecycleEnabled: true, customerMembershipsEnabled: true, dualMembershipsEnabled: true,
  employee: { canRead: true, canWrite: true }, customer: { canRead: false, canWrite: false },
  canAssignRoles: true, canManageAccount: true, canResetPassword: true,
}

function render(component, props = {}, { platformContext = true, capabilities = defaultCapabilities, self = false } = {}) {
  const success = data => ({ data, isSuccess: true, isFetching: false, isLoading: false, isError: false, refetch() {} })
  globalThis.__accountView = {
    store: { contextKey: 'platform-root', profile: { platformContext, user: { id: self ? userId : currentUserId } } },
    query(key) {
      if (key[0] === 'membership-capabilities') return success(capabilities)
      if (key[0] === 'tenants') return success([])
      if (key[0] === 'users') return success({ records: [account], total: 1, page: 1, size: 10 })
      throw new Error(`Unexpected query ${key[0]}`)
    },
  }
  const html = renderToStaticMarkup(createElement(component, { memberType: 'EMPLOYEE', ...props }))
  const buttons = [...html.matchAll(/<button\b[^>]*>[\s\S]*?<\/button>/g)].map(match => ({
    html: match[0], label: /aria-label="([^"]*)"/.exec(match[0])?.[1] ?? match[0].replace(/<[^>]*>/g, '').trim(),
  }))
  return { html, buttons, labels: buttons.map(button => button.label), visible: html.replace(/<[^>]*>/g, '') }
}

test('platform account permissions expose the account tab and a visible route to editing and password reset', () => {
  const { visible, labels } = render(MemberManagementPage)
  assert.match(visible, /员工管理/)
  assert.match(visible, /编辑账号资料.*重置密码/)
  assert.ok(labels.includes('账号安全管理'))
  assert.ok(labels.includes('管理账号安全'))
})

test('member maintenance permission alone never exposes global account management', () => {
  for (const options of [
    { capabilities: { ...defaultCapabilities, canManageAccount: false, canResetPassword: false } },
    { platformContext: false },
  ]) {
    const { visible, labels } = render(MemberManagementPage, {}, options)
    assert.equal(labels.includes('账号安全管理'), false)
    assert.equal(labels.includes('管理账号安全'), false)
    assert.doesNotMatch(visible, /编辑账号资料|重置密码/)
  }
})

test('the entry explains only the independently granted account operations', () => {
  const profileOnly = render(MemberManagementPage, {}, { capabilities: { ...defaultCapabilities, canResetPassword: false } })
  assert.match(profileOnly.visible, /编辑账号资料/)
  assert.doesNotMatch(profileOnly.visible, /重置密码/)
  const resetOnly = render(MemberManagementPage, {}, { capabilities: { ...defaultCapabilities, canManageAccount: false } })
  assert.match(resetOnly.visible, /重置登录密码/)
  assert.doesNotMatch(resetOnly.visible, /编辑账号资料|退役账号/)
})

test('the account directory restores edit, retirement, status and password controls by independent permission', () => {
  const both = render(UserDirectory, { canManageAccount: true, canResetPassword: true })
  for (const label of ['编辑账号', '退役账号', '重置账号密码', '切换全局账号 store.staff 状态']) assert.ok(both.labels.includes(label), label)
  const profileOnly = render(UserDirectory, { canManageAccount: true })
  assert.ok(profileOnly.labels.includes('编辑账号'))
  assert.equal(profileOnly.labels.includes('重置账号密码'), false)
  const resetOnly = render(UserDirectory, { canResetPassword: true })
  assert.ok(resetOnly.labels.includes('重置账号密码'))
  for (const label of ['编辑账号', '退役账号', '切换全局账号 store.staff 状态']) assert.equal(resetOnly.labels.includes(label), false, label)
})

test('the logged-in account cannot retire itself, change its status or reset its password here', () => {
  const { buttons } = render(UserDirectory, { canManageAccount: true, canResetPassword: true }, { self: true })
  for (const label of ['退役账号', '重置账号密码', '切换全局账号 store.staff 状态']) {
    const action = buttons.find(button => button.label === label)
    assert.ok(action, label)
    assert.match(action.html, /\bdisabled=/)
  }
  assert.doesNotMatch(buttons.find(button => button.label === '编辑账号').html, /\bdisabled=/)
})
