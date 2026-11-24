import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { fileURLToPath } from 'node:url'
import test from 'node:test'
import { build } from 'esbuild'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'

const doubles = {
  '@/hooks/use-auth-data': 'export const usePermissionsQuery = () => ({isSuccess:true,data:{permissions:["system:member-customization:read"]}});',
  '@tanstack/react-query': `
    export const useQuery = options => globalThis.__memberFixture.query(options.queryKey);
    export const useQueries = options => options.queries.map(query => globalThis.__memberFixture.query(query.queryKey));
    export const useQueryClient = () => ({ invalidateQueries() {} });`,
  '@/stores/auth': 'export const useAuthStore = selector => selector(globalThis.__memberFixture.store);',
  '@/hooks/use-authorized-paths': 'export const useAuthorizedPaths = () => ({ access: () => ({ status: "denied" }) });',
  '@/api/memberships': 'export const membershipsApi = {};',
  '@/api/tenants': 'export const tenantsApi = {};',
  '@/api/organizations': 'export const organizationsApi = {};',
  '@/lib/api': 'export const asArray = value => value; export const asPage = value => value;',
  '@/lib/format': 'export const useDebounced = value => value; export const formatDateTime = value => value; export const copyText = async () => {};',
  '@/components/EntityTreePicker': `
    import { createElement } from 'react';
    export const EntityTreePicker = props => createElement('button', { type: 'button', 'aria-label': props.ariaLabel, disabled: props.disabled }, props.placeholder);
    export const flattenPicker = nodes => nodes.flatMap(node => [node, ...flattenPicker(node.children ?? [])]);`,
  './MembershipActionDialog': 'export const MembershipActionDialog = () => null;',
}
const output = await build({
  entryPoints: [fileURLToPath(new URL('../src/pages/system/users/MembershipDirectory.tsx', import.meta.url))],
  bundle: true, write: false, platform: 'node', format: 'cjs', packages: 'external',
  tsconfig: fileURLToPath(new URL('../tsconfig.json', import.meta.url)),
  plugins: [{ name: 'membership-directory-fixture', setup(builder) {
    builder.onResolve({ filter: /.*/ }, args => Object.hasOwn(doubles, args.path)
      ? { path: args.path, namespace: 'fixture' } : undefined)
    builder.onLoad({ filter: /.*/, namespace: 'fixture' }, args => ({ loader: 'js', contents: doubles[args.path], resolveDir: fileURLToPath(new URL('../', import.meta.url)) }))
  } }],
})
const compiled = { exports: {} }
new Function('require', 'module', 'exports', output.outputFiles[0].text)(createRequire(import.meta.url), compiled, compiled.exports)
const { MembershipDirectory } = compiled.exports

const employeeId = '019a0000-0000-7000-8000-000000000001'
const otherMembershipId = '019a0000-0000-7000-8000-000000000002'
const userId = '019a0000-0000-7000-8000-000000000003'
const organizationId = '019a0000-0000-7000-8000-000000000004'
const tenantId = '019a0000-0000-7000-8000-000000000005'
const member = {
  id: employeeId, userId, organizationId, username: 'store.staff', realName: '张小明', phone: '13800000001',
  email: 'staff@example.test', memberType: 'EMPLOYEE', status: 'ENABLED', identityVersion: 3,
  departmentId: null, position: '店员', updatedAt: '2026-11-13T10:00:00Z',
}
const defaultCapabilities = {
  lifecycleEnabled: true, customerMembershipsEnabled: true, dualMembershipsEnabled: true,
  employee: { canRead: true, canWrite: false }, customer: { canRead: false, canWrite: false },
  canAssignRoles: false, canManageAccount: false, canResetPassword: false,
}

function render({ capabilities = defaultCapabilities, record = member, currentMembershipId = otherMembershipId } = {}) {
  const success = data => ({ data, isSuccess: true, isFetching: false, isLoading: false, isError: false, refetch() {} })
  globalThis.__memberFixture = {
    store: { contextKey: 'employee-view', identity: { membershipId: currentMembershipId } },
    query(key) {
      if (key[0] === 'membership-capabilities') return success(capabilities)
      if (key[0] === 'membership-tenants') return success([{ id: tenantId, name: '示例租户' }])
      if (key[0] === 'membership-org-tree') return success([{ id: organizationId, name: '中心门店', children: [] }])
      if (key[0] === 'memberships') return success({ records: [record], total: 1, page: 1, size: 10 })
      throw new Error(`Unexpected query ${key[0]}`)
    },
  }
  const html = renderToStaticMarkup(createElement(MembershipDirectory, { memberType: record.memberType, onManageEmployee() {} }))
  const buttons = [...html.matchAll(/<button\b[^>]*>[\s\S]*?<\/button>/g)].map(match => ({
    html: match[0], label: match[0].replace(/<[^>]*>/g, '').trim(),
  }))
  return { html, buttons, labels: buttons.map(button => button.label), visible: html.replace(/<[^>]*>/g, '') }
}

test('the member table renders name, account and phone instead of UUID-only rows', () => {
  const result = render()
  assert.match(result.visible, /张小明/)
  assert.match(result.visible, /@store\.staff/)
  assert.match(result.visible, /13800000001/)
  assert.match(result.visible, /示例租户 \/ 中心门店/)
  assert.doesNotMatch(result.visible, new RegExp(employeeId))
  assert.doesNotMatch(result.visible, new RegExp(userId))
  assert.match(result.html, new RegExp(`data-membership-id="${employeeId}"`))
})

test('read-only membership access omits creation and all member or role mutation actions', () => {
  const { labels } = render()
  assert.ok(labels.includes('资料'))
  for (const forbidden of ['新建员工', '新建客户', '启用', '停用', '删除', '替换身份', '部门岗位', '角色']) {
    assert.equal(labels.includes(forbidden), false, `${forbidden} must not render for a read-only member`)
  }
})

test('employee maintenance exposes concrete member actions without global account controls', () => {
  const { labels } = render({ capabilities: { ...defaultCapabilities,
    employee: { canRead: true, canWrite: true }, customer: { canRead: true, canWrite: true },
    canManageAccount: true, canResetPassword: true,
  } })
  for (const expected of ['新建员工', '资料', '停用', '删除']) assert.ok(labels.includes(expected), expected)
  for (const forbidden of ['停用成员', '启用成员', '删除关系']) assert.equal(labels.includes(forbidden), false)
  for (const forbidden of ['角色', '替换身份', '重置密码', '重置账号密码', '删除账号', '禁用账号', '启用账号']) {
    assert.equal(labels.includes(forbidden), false, `${forbidden} belongs to another permission or surface`)
  }
})

test('retired account-level role assignment stays hidden when member relations are unavailable', () => {
  const capabilities = { ...defaultCapabilities, canAssignRoles: true }
  const enabled = render({ capabilities })
  assert.equal(enabled.labels.includes('角色'), false)
  assert.equal(enabled.labels.includes('部门岗位'), false)
  assert.equal(enabled.labels.includes('停用'), false)
  const disabled = render({ capabilities, record: { ...member, status: 'DISABLED' } })
  assert.equal(disabled.labels.includes('角色'), false)
  const customer = render({ capabilities, record: { ...member, memberType: 'CUSTOMER', position: '' } })
  assert.equal(customer.labels.includes('角色'), false)
})

test('customer maintenance restores creation and lifecycle actions without employee-only controls', () => {
  const { labels } = render({
    record: { ...member, memberType: 'CUSTOMER', position: '' },
    capabilities: { ...defaultCapabilities,
      employee: { canRead: true, canWrite: true }, customer: { canRead: true, canWrite: true },
      canAssignRoles: true,
    },
  })
  for (const expected of ['新建客户', '资料', '停用', '删除']) assert.ok(labels.includes(expected), expected)
  for (const forbidden of ['新建员工', '部门岗位', '角色', '员工授权', '替换身份', '停用成员', '启用成员', '删除关系']) {
    assert.equal(labels.includes(forbidden), false, `${forbidden} must not render for customers`)
  }
  for (const memberType of ['EMPLOYEE', 'CUSTOMER']) {
    const disabled = render({ record: { ...member, memberType, position: '', status: 'DISABLED' }, capabilities: {
      ...defaultCapabilities, employee: { canRead: true, canWrite: true }, customer: { canRead: true, canWrite: true },
    } })
    assert.ok(disabled.labels.includes('启用'))
    assert.ok(disabled.labels.includes('删除'))
    assert.equal(disabled.labels.includes('停用'), false)
    assert.equal(disabled.labels.includes('替换身份'), false)
  }
})

test('current employee identity retains readable details but cannot disable or delete itself', () => {
  const { buttons } = render({ currentMembershipId: employeeId, capabilities: { ...defaultCapabilities,
    employee: { canRead: true, canWrite: true }, customer: { canRead: true, canWrite: true },
  } })
  for (const label of ['停用', '删除']) {
    const button = buttons.find(item => item.label === label)
    assert.ok(button, `${label} action should communicate why it is unavailable`)
    assert.match(button.html, /\bdisabled=/)
    assert.match(button.html, /当前登录使用的员工身份/)
  }
  assert.equal(buttons.some(item => item.label === '替换身份'), false)
  assert.doesNotMatch(buttons.find(item => item.label === '资料').html, /\bdisabled=/)
})

test('candidate relation entry replaces legacy writes and is visible for position read-only access', () => {
  const { labels } = render({ capabilities: { ...defaultCapabilities,
    employeeRelations: { enabled: true, canReadDepartments: false, canReadPositions: true },
    canAssignRoles: true,
  } })
  assert.ok(labels.includes('关系'))
  assert.ok(!labels.includes('部门岗位'))
  assert.ok(!labels.includes('角色'))
})
