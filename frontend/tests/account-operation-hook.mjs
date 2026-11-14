import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { fileURLToPath } from 'node:url'
import test from 'node:test'
import { build } from 'esbuild'

const output = await build({
  entryPoints: [fileURLToPath(new URL('../src/pages/system/users/useAccountOperationRecovery.ts', import.meta.url))],
  bundle: true, write: false, platform: 'node', format: 'cjs', packages: 'external',
  tsconfig: fileURLToPath(new URL('../tsconfig.json', import.meta.url)),
  plugins: [{ name: 'hook-isolation', setup(builder) {
    builder.onResolve({ filter: /^(react|@\/api\/users)$/ }, args => ({ path: args.path, namespace: 'test-double' }))
    builder.onLoad({ filter: /.*/, namespace: 'test-double' }, args => ({ loader: 'js', contents: args.path === 'react'
      ? 'export const useState = (...args) => globalThis.__accountHooks.useState(...args); export const useRef = (...args) => globalThis.__accountHooks.useRef(...args); export const useEffect = (...args) => globalThis.__accountHooks.useEffect(...args);'
      : 'export const usersApi = { accountOperation: (...args) => globalThis.__accountApi.accountOperation(...args), recoverAccountOperation: (...args) => globalThis.__accountApi.recoverAccountOperation(...args) };' }))
  } }],
})
const compiled = { exports: {} }
new Function('require', 'module', 'exports', output.outputFiles[0].text)(createRequire(import.meta.url), compiled, compiled.exports)
const { useAccountOperationRecovery } = compiled.exports
const operationId = '019a0000-0000-7000-8000-000000000001'
const targetUserId = '019a0000-0000-7000-8000-000000000002'

function memoryStorage() {
  const rows = new Map()
  return { rows, getItem: key => rows.get(key) ?? null, setItem: (key, value) => rows.set(key, value), removeItem: key => rows.delete(key) }
}

function mount(storage, namespace = 'employee-a') {
  const slots = [], cleanup = [], recovered = []
  let cursor = 0
  const hooks = {
    useState(initial) {
      const index = cursor++
      if (!(index in slots)) slots[index] = typeof initial === 'function' ? initial() : initial
      return [slots[index], value => { slots[index] = typeof value === 'function' ? value(slots[index]) : value }]
    },
    useRef(initial) { const index = cursor++; return slots[index] ??= { current: initial } },
    useEffect(effect) { const index = cursor++; if (!(index in slots)) { slots[index] = true; cleanup.push(effect()) } },
  }
  const render = (scope = namespace) => {
    cursor = 0
    globalThis.__accountHooks = hooks
    globalThis.window = { sessionStorage: storage }
    return useAccountOperationRecovery(scope, pending => recovered.push(pending))
  }
  return { render, recovered, unmount: () => cleanup.forEach(fn => fn?.()) }
}

function deferred() {
  let resolve, reject
  const promise = new Promise((yes, no) => { resolve = yes; reject = no })
  return { promise, resolve, reject }
}

test('a pending write is persisted before dispatch and synchronously prevents double submission', async () => {
  const storage = memoryStorage(), view = mount(storage), response = deferred()
  const hook = view.render()
  let sends = 0
  const first = hook.run('RESET_PASSWORD', targetUserId, () => {
    sends++
    const stored = JSON.parse(storage.getItem('account-operation:employee-a'))
    assert.equal(stored.operationId, null)
    assert.equal(stored.action, 'RESET_PASSWORD')
    return response.promise
  })
  await assert.rejects(hook.run('RESET_PASSWORD', targetUserId, async () => { sends++; return {} }), /先恢复原操作/)
  assert.equal(sends, 1)
  assert.equal(view.render().blocked, true)
  response.resolve({ ok: true })
  assert.deepEqual(await first, { ok: true })
  assert.equal(view.render().state.phase, 'completed')
  assert.equal(storage.getItem('account-operation:employee-a'), null)
})

test('unknown writes survive remount and restore only through the original operation receipt', async () => {
  const storage = memoryStorage(), firstView = mount(storage)
  await assert.rejects(firstView.render().run('RESET_PASSWORD', targetUserId, async () => {
    throw Object.assign(new Error('账号操作后续工作待恢复'), { status: 409, operationId })
  }), /待恢复/)
  firstView.unmount()
  const secondView = mount(storage), calls = []
  globalThis.__accountApi = {
    accountOperation: async id => { calls.push(['read', id]); return { operationId: id, state: 'UNKNOWN' } },
    recoverAccountOperation: async id => { calls.push(['recover', id]); return { ok: true, operationId: id } },
  }
  assert.equal(secondView.render().blocked, true)
  await secondView.render().recover()
  assert.deepEqual(calls, [['read', operationId], ['recover', operationId]])
  assert.equal(secondView.render().blocked, false)
  assert.equal(secondView.recovered.length, 1)
  assert.equal(secondView.recovered[0].action, 'RESET_PASSWORD')
  assert.equal(storage.getItem('account-operation:employee-a'), null)
})

test('a missing operation ID remains blocked after reload and cannot invent a successful recovery', async () => {
  const storage = memoryStorage(), view = mount(storage)
  await assert.rejects(view.render().run('SET_STATUS', targetUserId, async () => { throw new TypeError('连接中断') }), /连接中断/)
  view.unmount()
  const restored = mount(storage)
  assert.equal(restored.render().pending.operationId, null)
  await assert.rejects(restored.render().recover(), /缺少可查询/)
  assert.equal(restored.render().blocked, true)
  assert.equal(restored.recovered.length, 0)
})

test('an explicitly rejected original operation unlocks without reporting success', async () => {
  const storage = memoryStorage(), view = mount(storage)
  await assert.rejects(view.render().run('RETIRE', targetUserId, async () => {
    throw Object.assign(new Error('结果未知'), { status: 409, operationId })
  }))
  globalThis.__accountApi = {
    accountOperation: async () => ({ operationId, state: 'REJECTED' }),
    recoverAccountOperation: async () => assert.fail('rejected operation must not be recovered as success'),
  }
  await view.render().recover()
  assert.equal(view.render().blocked, false)
  assert.equal(view.render().state.phase, 'failed')
  assert.match(view.render().state.message, /未执行/)
  assert.equal(view.recovered.length, 0)
})

test('recovery failure and invalid receipts retain the original pending operation', async () => {
  const storage = memoryStorage(), view = mount(storage)
  await assert.rejects(view.render().run('UPDATE_PROFILE', targetUserId, async () => {
    throw Object.assign(new Error('结果未知'), { status: 409, operationId })
  }))
  globalThis.__accountApi = {
    accountOperation: async () => ({ operationId, state: 'COMPLETED' }),
    recoverAccountOperation: async () => ({ ok: true, operationId: targetUserId }),
  }
  await assert.rejects(view.render().recover(), /有效完成回执/)
  assert.equal(view.render().blocked, true)
  assert.equal(view.render().pending.operationId, operationId)
  globalThis.__accountApi.accountOperation = async () => { throw Object.assign(new Error('没有权限'), { status: 403 }) }
  await assert.rejects(view.render().recover(), /没有权限/)
  assert.equal(view.render().state.phase, 'unknown')
  assert.equal(view.recovered.length, 0)
})

test('switching the view during recovery does not send a follow-up in the new identity', async () => {
  const storage = memoryStorage(), view = mount(storage), reading = deferred()
  await assert.rejects(view.render().run('UPDATE_PROFILE', targetUserId, async () => {
    throw Object.assign(new Error('结果未知'), { status: 409, operationId })
  }))
  globalThis.__accountApi = {
    accountOperation: () => reading.promise,
    recoverAccountOperation: async () => assert.fail('context switch must retire the old recovery'),
  }
  const recovering = view.render().recover()
  assert.equal(view.render('employee-b').blocked, false)
  reading.resolve({ operationId, state: 'UNKNOWN' })
  await assert.rejects(recovering, /身份已变化/)
  assert.equal(view.render('employee-b').state.phase, 'idle')
  assert.equal(view.recovered.length, 0)
  assert.ok(storage.getItem('account-operation:employee-a'))
})

test('unavailable persistence rejects before sending and does not remain in loading', async () => {
  const storage = memoryStorage(), view = mount(storage)
  storage.setItem = () => { throw new Error('storage blocked') }
  await assert.rejects(view.render().run('SET_STATUS', targetUserId, async () => assert.fail('must not dispatch without recovery metadata')), /恢复记录/)
  assert.equal(view.render().state.phase, 'failed')
  assert.equal(view.render().blocked, false)
})

test('unknown CREATE is persisted without an account ID or password and blocks a sibling account panel', async () => {
  const storage = memoryStorage(), creator = mount(storage), accounts = mount(storage)
  const accountHookBeforeCreate = accounts.render()
  await assert.rejects(creator.render().run('CREATE', null, async () => {
    throw new TypeError('创建响应丢失')
  }), /创建响应丢失/)
  const saved = JSON.parse(storage.getItem('account-operation:employee-a'))
  assert.equal(saved.action, 'CREATE')
  assert.equal(saved.targetUserId, null)
  assert.equal(saved.operationId, null)
  assert.deepEqual(Object.keys(saved).sort(), ['action', 'createdAt', 'operationId', 'targetUserId'])
  await assert.rejects(accountHookBeforeCreate.run('RESET_PASSWORD', targetUserId, async () => assert.fail('must not overwrite pending creation')), /先恢复原操作/)
  creator.unmount()
  const reopened = mount(storage)
  assert.equal(reopened.render().blocked, true)
  assert.equal(reopened.render().pending.action, 'CREATE')
})

test('creation recovery passes the persisted action instead of assuming what the current dialog created', async () => {
  const storage = memoryStorage(), accounts = mount(storage)
  await assert.rejects(accounts.render().run('SET_STATUS', targetUserId, async () => {
    throw Object.assign(new Error('结果未知'), { status: 409, operationId })
  }))
  const creator = mount(storage)
  globalThis.__accountApi = {
    accountOperation: async () => ({ operationId, state: 'UNKNOWN' }),
    recoverAccountOperation: async () => ({ ok: true, operationId }),
  }
  await creator.render().recover()
  assert.equal(creator.recovered[0].action, 'SET_STATUS')
  assert.equal(creator.recovered[0].targetUserId, targetUserId)
})
