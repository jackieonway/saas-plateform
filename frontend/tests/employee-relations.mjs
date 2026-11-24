import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { fileURLToPath } from 'node:url'
import test from 'node:test'
import { build } from 'esbuild'

const paths = {
  hook: 'src/pages/system/users/useEmployeeRelations.ts',
  model: 'src/pages/system/users/employee-relations-model.ts',
  api: 'src/api/member-relations.ts',
}
const doubles = {
  react: 'export const useState = (...args) => globalThis.fixture.hooks.useState(...args); export const useRef = (...args) => globalThis.fixture.hooks.useRef(...args); export const useEffect = (...args) => globalThis.fixture.hooks.useEffect(...args);',
  '@/stores/auth': 'export const useAuthStore = Object.assign(selector => selector(globalThis.fixture.auth), {getState: () => globalThis.fixture.auth});',
  '@/lib/api': `export class ApiError extends Error { constructor(message, code, status) { super(message); this.status = status; this.code = code; } }
    export const api = Object.fromEntries(['get','post','put'].map(method => [method, (...args) => globalThis.fixture.http(method, ...args)]));`,
}

async function compile(entries) {
  const output = await build({
    stdin: { contents: entries, resolveDir: fileURLToPath(new URL('../', import.meta.url)) },
    bundle: true, write: false, platform: 'node', format: 'cjs', packages: 'external',
    tsconfig: fileURLToPath(new URL('../tsconfig.json', import.meta.url)),
    plugins: [{ name: 'employee-relations-fixture', setup(builder) {
      builder.onResolve({ filter: /.*/ }, args => Object.hasOwn(doubles, args.path) ? { path: args.path, namespace: 'fixture' } : undefined)
      builder.onLoad({ filter: /.*/, namespace: 'fixture' }, args => ({ loader: 'js', contents: doubles[args.path] }))
    } }],
  })
  const compiled = { exports: {} }
  new Function('require', 'module', 'exports', output.outputFiles[0].text)(createRequire(import.meta.url), compiled, compiled.exports)
  return compiled.exports
}

const { useEmployeeRelations, relationCounts, rowChanges, optionLabel, draftProblem, memberRelationsApi, ApiError } = await compile(
  Object.values(paths).map(path => `export * from './${path}';`).join('\n') + "\nexport { ApiError } from '@/lib/api';",
)
const id = n => `019a0000-0000-7000-8000-${String(n).padStart(12, '0')}`
const target = { tenantId: id(1), organizationId: id(2), membershipId: id(3) }
const access = { departments: true, 'position-assignments': true, roles: true }
const current = '2020-01-01T00:00:00Z'
const initial = { departments: [], positions: [], roles: [] }
const group = { departments: 'departments', 'position-assignments': 'positions', roles: 'roles' }
const common = n => ({ id: id(n), status: 'ENABLED', validFrom: current, validUntil: null })
const department = n => ({ ...common(n), departmentId: id(n + 100), isPrimary: n === 10 })
const position = (n, departmentId) => ({ ...common(n), positionId: id(500), departmentId })
const role = n => ({ ...common(n), roleId: id(n + 100) })
const flush = () => new Promise(resolve => setImmediate(resolve))

function mount(storage = new Map(), auth = { sessionId: 'session-a', contextKey: 'employee-a', contextEpoch: 1, contextSwitching: false }) {
  const slots = [], cleanups = [], calls = []
  let cursor = 0, saved = 0, preview, receipt, snapshot = structuredClone(initial), revision = 1
  const control = { auth, calls, storage, failure: null, delayed: null, noReceipt: false, readonlyPositions: false,
    get saved() { return saved }, get snapshot() { return snapshot }, get preview() { return preview } }
  const state = kind => ({ target, items: snapshot[group[kind]], version: String(revision).padStart(64, '0'),
    canManage: kind !== 'position-assignments' || !control.readonlyPositions,
    readOnlyReason: null, limits: { maxActive: 8, maxRequestItems: 128 } })
  const hooks = {
    useState(initial) { const index = cursor++; if (!(index in slots)) slots[index] = initial; return [slots[index], value => { slots[index] = value }] },
    useRef(initial) { const index = cursor++; return slots[index] ??= { current: initial } },
    useEffect(effect) { const index = cursor++; if (!(index in slots)) { slots[index] = true; cleanups.push(effect()) } },
  }
  globalThis.sessionStorage = { getItem: key => storage.get(key) ?? null, setItem: (key, value) => storage.set(key, value), removeItem: key => storage.delete(key) }
  globalThis.fixture = { hooks, auth, async http(method, path, body) {
    calls.push({ method, path, body })
    const kind = path.split('/').at(-1)
    if (method === 'get' && path.includes('/permission-operations/')) {
      if (control.noReceipt || !receipt) throw new ApiError('未找到', 'NOT_FOUND', 404)
      return receipt
    }
    if (method === 'get' && path.startsWith('/api/permission-options')) {
      assert.equal(new URL(path, 'https://fixture.test').searchParams.get('membershipId'), target.membershipId)
      return { ...state('departments'), records: [{ id: id(110), name: '收货组', parentId: id(109), path: [{ id: id(109), name: '仓配中心' }, { id: id(110), name: '收货组' }] }] }
    }
    if (method === 'get') return state(kind)
    if (method === 'post') {
      assert.equal(path, '/api/permission-previews')
      assert.deepEqual(body.target, target)
      const { kind, request } = body
      const relevant = group[kind]
      if (request.items.length > 8) throw new ApiError('关联区间最多8条', 'BAD_REQUEST', 400)
      const removed = snapshot[relevant].filter(row => !request.items.some(item => item.id === row.id))
        .map(row => ({ ...row, validUntil: '2021-01-01T00:00:00Z' }))
      const after = { ...snapshot, [relevant]: [...request.items, ...removed] }
      const ended = []
      if (kind === 'departments') after.positions = snapshot.positions.map(row => {
        if (row.departmentId && removed.find(item => item.departmentId === row.departmentId)) {
          ended.push(row.id)
          return { ...row, validUntil: '2021-01-01T00:00:00Z' }
        }
        return row
      })
      const normalized = { ...request, reason: '服务端规范化原因', items: request.items.map(row => ({ ...row, validFrom: current })),
        ...(kind === 'departments' ? { endPositionAssignmentIds: ended } : {}), previewToken: 'preview-fixture' }
      preview = { kind, target, version: state(kind).version, before: snapshot, after, request: normalized,
        endPositionAssignmentIds: ended, previewToken: normalized.previewToken, expiresAt: '2099-01-01T00:00:00Z' }
      return preview
    }
    if (method === 'put') {
      assert.equal(storage.size, 1, '发送前已保存操作编号')
      assert.deepEqual(body, preview.request)
      if (control.failure === 409) { revision++; throw new ApiError('关联版本已变化', 'CONFLICT', 409) }
      snapshot = preview.after
      revision++
      receipt = { ...state(kind), auditId: 7, operationId: body.operationId }
      if (control.delayed) await control.delayed
      if (control.failure === 0) throw new ApiError('响应读取失败', 'NETWORK_ERROR', 0)
      return receipt
    }
    throw new Error('意外请求')
  } }
  control.render = () => { cursor = 0; return useEmployeeRelations(target, access, () => saved++) }
  control.close = () => cleanups.forEach(cleanup => cleanup())
  control.prepare = async (kind, rows) => {
    const editor = control.render()
    await editor.preview(kind, editor.load.states[kind], rows, '调整关联')
    return control.render()
  }
  control.render()
  return control
}

test('多部门路径、主部门、同一岗位的组织级与部门级任职以及角色均可整组保存', async () => {
  const app = mount()
  await flush()
  const catalog = await memberRelationsApi.options('departments', target)
  assert.equal(optionLabel(catalog.records[0]), '仓配中心 / 收货组')
  assert.equal(catalog.records[0].parentId, id(109))
  for (const [kind, rows] of [['departments', [department(10), department(11)]],
    ['position-assignments', [position(20, null), position(21, department(10).departmentId)]], ['roles', [role(30)]]]) {
    const editor = await app.prepare(kind, rows)
    assert.ok(editor.review)
    await editor.save()
    assert.deepEqual(app.render().load.states[kind].items, rows)
    assert.equal(app.storage.size, 0)
  }
  assert.equal(app.saved, 3)
  const editor = await app.prepare('departments', [department(11)])
  assert.deepEqual(editor.review.preview.endPositionAssignmentIds, [id(21)])
  assert.equal(rowChanges(editor.review.preview.before, editor.review.preview.after, 'departments')[0].row.validUntil, '2021-01-01T00:00:00Z')
  await editor.save()
  assert.equal(app.render().load.states['position-assignments'].items[0].validUntil, null)
  assert.equal(app.render().load.states['position-assignments'].items[1].validUntil, '2021-01-01T00:00:00Z')
})

test('三类各 8 条可保存，超限提示不代替服务端拒绝', async () => {
  const app = mount()
  await flush()
  for (const [kind, make] of [['departments', department], ['position-assignments', n => position(n, n === 10 ? null : department(n).departmentId)], ['roles', role]]) {
    const eight = Array.from({ length: 8 }, (_, i) => make(i + 10))
    const nine = [...eight, make(18)]
    assert.deepEqual(relationCounts(eight, Date.now()), { active: 8, peak: 8 })
    assert.deepEqual(relationCounts(nine, Date.now()), { active: 9, peak: 9 })
    await (await app.prepare(kind, eight)).save()
    assert.equal(app.render().load.states[kind].items.length, 8)
    const blocked = await app.prepare(kind, nine)
    assert.match(blocked.notice, /关联区间最多8条/)
    assert.equal(blocked.review, null)
  }
  assert.equal(app.calls.filter(call => call.method === 'put').length, 3)
})

test('有效期按带时区的半开区间和微秒计算，停用不占名额', () => {
  const border = '2030-01-01T09:00:00.000001+08:00'
  const before = [...Array.from({ length: 8 }, (_, i) => ({ ...role(i + 10), validUntil: border })),
    { ...role(30), status: 'DISABLED' }]
  assert.equal(relationCounts([...before, { ...role(31), validFrom: '2030-01-01T01:00:00.000001Z' }], Date.now()).peak, 8)
  assert.equal(relationCounts([...before, { ...role(31), validFrom: '2030-01-01T01:00:00Z' }], Date.now()).peak, 9)
  assert.match(draftProblem([{ ...role(31), validFrom: '2030-01-01T01:00:00' }], '调整', 128), /时区/)
  assert.match(draftProblem([{ ...role(31), validFrom: border, validUntil: border }], '调整', 128), /结束时间/)
})

test('版本冲突丢弃预览并重读，保留明确服务端错误', async () => {
  const app = mount()
  await flush()
  const editor = await app.prepare('roles', [role(30)])
  app.failure = 409
  await editor.save()
  const fresh = app.render()
  assert.equal(fresh.review, null)
  assert.equal(fresh.load.states.roles.version.at(-1), '2')
  assert.match(fresh.notice, /关联版本已变化.*已重新读取/)
  assert.equal(app.storage.size, 0)
  assert.equal(app.calls.filter(call => call.method === 'put').length, 1)
})

test('未知结果只查原操作，404 后保留记录，成功回执后才重新开放写入', async () => {
  const app = mount()
  await flush()
  app.failure = 0
  await (await app.prepare('roles', [role(30)])).save()
  assert.match(app.render().notice, /不会自动重发/)
  assert.deepEqual(Object.keys(JSON.parse([...app.storage.values()][0])).sort(), ['kind', 'operationId'])
  app.noReceipt = true
  await app.render().recover()
  assert.ok(app.render().pending)
  assert.match(app.render().notice, /不代表原操作未执行/)
  app.noReceipt = false
  await app.render().recover()
  assert.equal(app.render().pending, null)
  assert.equal(app.saved, 1)
  assert.equal(app.calls.filter(call => call.method === 'put').length, 1)
})

test('组织变化、会话变化和切回同一上下文均阻止迟到写回', async () => {
  for (const replacement of [{ contextKey: 'employee-b' }, { sessionId: 'session-b' }, { contextEpoch: 3 }]) {
    const app = mount()
    await flush()
    const editor = await app.prepare('roles', [role(30)])
    let release
    app.delayed = new Promise(resolve => { release = resolve })
    const saving = editor.save()
    Object.assign(app.auth, replacement)
    release()
    await saving
    assert.equal(app.saved, 0)
    assert.equal(app.calls.filter(call => call.method === 'get').length, 3)
    assert.equal(app.render().load.states.roles.items.length, 0)
    app.close()
  }
})

test('可读取任职但无管理权时不会预览或写入', async () => {
  const app = mount()
  app.readonlyPositions = true
  await flush()
  await app.render().reload()
  const editor = await app.prepare('position-assignments', [position(20, null)])
  assert.equal(editor.load.states['position-assignments'].canManage, false)
  assert.equal(editor.review, null)
  assert.ok(app.calls.every(call => call.method === 'get'))
})
