import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { readFile } from 'node:fs/promises'
import { fileURLToPath } from 'node:url'
import test from 'node:test'
import { build } from 'esbuild'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'

async function compile(entry, doubles = {}, privateExports = '') {
  const result = await build({ entryPoints: [fileURLToPath(new URL(entry, import.meta.url))], bundle: true, write: false, platform: 'node', format: 'cjs', packages: 'external',
    tsconfig: fileURLToPath(new URL('../tsconfig.json', import.meta.url)), plugins: [{ name: 'positions-fixture', setup(builder) {
      builder.onResolve({ filter: /.*/ }, args => Object.hasOwn(doubles, args.path) ? { path: args.path, namespace: 'fixture' } : undefined)
      builder.onLoad({ filter: /.*/, namespace: 'fixture' }, args => ({ loader: 'js', contents: doubles[args.path], resolveDir: fileURLToPath(new URL('../', import.meta.url)) }))
      if (privateExports) builder.onLoad({ filter: /UsersPage\.tsx$/ }, async args => ({ loader: 'tsx', contents: await readFile(args.path, 'utf8') + '\nexport { ' + privateExports + ' };' }))
    } }] })
  const compiled = { exports: {} }
  new Function('require', 'module', 'exports', result.outputFiles[0].text)(createRequire(import.meta.url), compiled, compiled.exports)
  return compiled.exports
}
const base = {
  '@tanstack/react-query': `export const useQuery = options => { globalThis.__positionView.queries.push(options); return globalThis.__positionView.query(options); }; export const useQueries = () => []; export const useQueryClient = () => ({invalidateQueries() {}}); export const useMutation = () => ({});`,
  '@/stores/auth': 'export const useAuthStore = selector => selector(globalThis.__positionView.store);',
  '@/api/positions': 'export const positionsApi = {};',
  '@/components/ui/select': `import {createElement} from 'react'; export const Select = props => createElement('select', {disabled:props.disabled, value:props.value, onChange() {}}, props.children); export const SelectItem = props => createElement('option', {value:props.value,disabled:props.disabled},props.children); export const SelectContent = props => props.children; export const SelectTrigger = () => null; export const SelectValue = () => null;`,
}
const { PositionSelect } = await compile('../src/components/PositionSelect.tsx', base)
const { default: PositionsPage } = await compile('../src/pages/system/positions/PositionsPage.tsx', {
  ...base, '@/components/EntityTreePicker': `import {createElement} from 'react'; export const EntityTreePicker = props => createElement('div', {'data-scope':JSON.stringify(props.nodes)},props.nodes.map(node => node.name).join(','));`,
})
const child = '019a0000-0000-7000-8000-000000000001'
const root = '019a0000-0000-7000-8000-000000000002'
const orgTree = [{ id: root, name: '上级总部', code: 'hq', children: [{ id: child, name: '当前门店', code: 'store', children: [] }] }]
const position = { id: '019a0000-0000-7000-8000-000000000003', organizationId: child, name: '营业员', code: 'staff', status: 'ENABLED', description: '', sortOrder: 1, memberCount: 0 }
const success = data => ({ data, isSuccess: true, isLoading: false, isFetching: false, isError: false })
function fixture() {
  globalThis.__positionView = {
    store: { contextKey: 'store-employee-context', profile: { organization: { id: child, name: '当前门店' } } }, queries: [],
    query: options => options.queryKey[0] === 'position-organizations' ? success(orgTree) : success([position, { ...position, id: root, organizationId: root, name: '上级专属岗位' }]),
  }
  return globalThis.__positionView
}

test('岗位选择按身份和组织隔离，只展示当前组织岗位且不允许自由输入', () => {
  const context = fixture()
  const html = renderToStaticMarkup(createElement(PositionSelect, { organizationId: child, value: '营业员', onChange() {} }))
  assert.match(html, /营业员/)
  assert.doesNotMatch(html, /上级专属岗位|<input/)
  assert.deepEqual(context.queries[0].queryKey, ['position-options', 'store-employee-context', child])
  assert.equal(context.queries[0].enabled, true)
})
test('未选择组织时不查询岗位，既有停用岗位只读保留', () => {
  let context = fixture()
  const empty = renderToStaticMarkup(createElement(PositionSelect, { organizationId: '', value: '', onChange() {} }))
  assert.equal(context.queries[0].enabled, false)
  assert.match(empty, /disabled/)
  context = fixture()
  const retained = renderToStaticMarkup(createElement(PositionSelect, { organizationId: child, value: '旧岗位', onChange() {} }))
  assert.match(retained, /旧岗位（已停用或未登记）/)
  assert.match(retained, /option[^>]*value="__retained"[^>]*disabled/)
})
test('岗位管理选择器裁剪到当前组织，即使响应包含祖先也不能选择上级', () => {
  fixture()
  const html = renderToStaticMarkup(createElement(PositionsPage))
  assert.match(html, /岗位管理|新增岗位/)
  assert.doesNotMatch(html, /上级总部/)
  assert.doesNotMatch(html, /上级专属岗位/)
  assert.deepEqual(globalThis.__positionView.queries.find(query => query.queryKey[0] === 'positions').queryKey, ['positions', 'store-employee-context', child])
})
test('岗位接口发送可写字段，并为员工分配指定用途和组织', async () => {
  const calls = []
  globalThis.__positionTransport = (method, ...args) => { calls.push([method, ...args]); return Promise.resolve([]) }
  const { positionsApi } = await compile('../src/api/positions.ts', { '@/lib/api': `export const api = Object.fromEntries(['get','post','put','del'].map(method => [method,(...args) => globalThis.__positionTransport(method,...args)]));` })
  await positionsApi.update(position.id, position)
  assert.equal(calls[0][2].id, undefined)
  assert.equal(calls[0][2].memberCount, undefined)
  await positionsApi.list(child, undefined, 'member-assignment')
  assert.match(calls[1][1], new RegExp(`organizationId=${child}&purpose=member-assignment`))
})

const memberDoubles = {
  ...base, '@/lib/api': 'export const asArray = value => value; export const asPage = value => value;',
  '@/api/users': 'export const usersApi = { memberships: async () => globalThis.__positionView.memberships };',
  '@/api/departments': 'export const departmentsApi = {};', '@/api/tenants': 'export const tenantsApi = {};', '@/api/organizations': 'export const organizationsApi = {};', '@/api/roles': 'export const rolesApi = {};', '@/api/memberships': 'export const membershipsApi = {};',
  './MembershipDirectory': 'export const MembershipDirectory = () => null;',
}
const { MembershipDialog, MembershipRowEditor } = await compile('../src/pages/system/users/UsersPage.tsx', memberDoubles, 'MembershipDialog, MembershipRowEditor')
test('员工部门岗位弹窗以当前身份隔离查询，并拒绝上级成员响应', async () => {
  const context = fixture()
  context.query = () => ({ isLoading: true })
  context.memberships = [{ organizationId: root, memberType: 'EMPLOYEE', position: '上级岗位' }]
  renderToStaticMarkup(createElement(MembershipDialog, { user: { id: 'account', username: 'staff' }, allOrgTree: orgTree[0].children, onClose() {}, onSaved() {} }))
  const query = context.queries.find(query => query.queryKey[0] === 'user-memberships')
  assert.deepEqual(query.queryKey, ['user-memberships', 'store-employee-context', 'account'])
  await assert.rejects(query.queryFn(), /组织范围已变化/)
  context.memberships = [{ organizationId: child, memberType: 'EMPLOYEE', position: '营业员' }]
  assert.equal((await query.queryFn())[0].organizationId, child)
})
test('员工部门目录缓存绑定身份，岗位编辑使用选择控件', () => {
  const context = fixture()
  context.query = query => query.queryKey[0] === 'dept-tree' ? success([]) : success([position])
  const html = renderToStaticMarkup(createElement(MembershipRowEditor, { index: 0, row: { organizationId: child, departmentId: null, position: '营业员' }, allOrgTree: orgTree[0].children, onChange() {}, onRemove() {} }))
  assert.deepEqual(context.queries.find(query => query.queryKey[0] === 'dept-tree').queryKey, ['dept-tree', 'member-assignment', 'store-employee-context', child])
  assert.match(html, /<select/)
  assert.doesNotMatch(html, /职位,如:数据分析师/)
})
