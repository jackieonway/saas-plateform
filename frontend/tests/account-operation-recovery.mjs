import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { fileURLToPath } from 'node:url'
import test from 'node:test'
import { build } from 'esbuild'

const output = await build({
  entryPoints: [fileURLToPath(new URL('../src/pages/system/users/account-operation.ts', import.meta.url))],
  bundle: true, write: false, platform: 'node', format: 'cjs', packages: 'external',
  tsconfig: fileURLToPath(new URL('../tsconfig.json', import.meta.url)),
})
const compiled = { exports: {} }
new Function('require', 'module', 'exports', output.outputFiles[0].text)(createRequire(import.meta.url), compiled, compiled.exports)
const {
  extractAccountOperation, accountOperationInitial, accountOperationBlocked,
  accountOperationStarted, accountOperationFailure, accountOperationRecovering,
  accountOperationRecoveryFailure, accountOperationCompleted,
  writePendingAccountOperation, readPendingAccountOperation,
} = compiled.exports

const operationId = '019a0000-0000-7000-8000-000000000001'
const targetUserId = '019a0000-0000-7000-8000-000000000002'

test('accepted account operations remain blocked on a conflict and recover by the original ID', () => {
  const initial = accountOperationStarted(accountOperationInitial())
  assert.equal(accountOperationBlocked(initial), true)
  const pending = accountOperationFailure({ status: 409, message: `账号操作后续工作待恢复，操作编号 ${operationId}；请查询原操作结果` })
  assert.equal(pending.phase, 'unknown')
  assert.equal(pending.operationId, operationId)
  assert.throws(() => accountOperationStarted(pending), /先恢复原操作/)
  const recovering = accountOperationRecovering(pending)
  assert.equal(recovering.operationId, operationId)
  assert.equal(accountOperationBlocked(recovering), true)
  const stillPending = accountOperationRecoveryFailure(recovering, { status: 403, message: '当前无查询权限' })
  assert.equal(stillPending.phase, 'unknown')
  assert.equal(stillPending.operationId, operationId)
  assert.equal(accountOperationBlocked(stillPending), true)
  assert.equal(accountOperationBlocked(accountOperationCompleted()), false)
})

test('structured operation IDs take precedence and invalid IDs cannot become recovery targets', () => {
  assert.equal(extractAccountOperation({ status: 409, operationId: operationId.toUpperCase(), message: '待确认' }).operationId, operationId)
  assert.equal(extractAccountOperation({ status: 409, operationId: 'not-a-uuid', message: `操作编号：${operationId}` }).operationId, operationId)
  assert.equal(extractAccountOperation({ status: 409, operationId: 'not-a-uuid', message: '无效输入' }).operationId, null)
  assert.equal(extractAccountOperation({ status: 409, message: `操作编号 ${operationId}0` }).operationId, null)
})

test('transport failures without an operation ID do not invite a duplicate password reset', () => {
  for (const error of [new TypeError('网络请求失败'), { status: 0, message: '网络请求失败' }, { status: 503, message: '服务暂不可用' }]) {
    const pending = accountOperationFailure(error)
    assert.equal(pending.phase, 'unknown')
    assert.equal(pending.operationId, null)
    assert.equal(accountOperationBlocked(pending), true)
    assert.throws(() => accountOperationStarted(pending), /先恢复原操作/)
    assert.throws(() => accountOperationRecovering(pending), /重新读取账号状态/)
  }
})

test('an explicit rejected write exits loading and remains available for a corrected attempt', () => {
  const rejected = accountOperationFailure({ status: 403, message: '不能重置该账号密码' })
  assert.equal(rejected.phase, 'failed')
  assert.equal(accountOperationBlocked(rejected), false)
  assert.equal(accountOperationStarted(rejected).phase, 'submitting')
})

test('pending storage preserves recoverable metadata while omitting passwords and payloads', () => {
  const rows = new Map()
  const storage = { getItem: key => rows.get(key) ?? null, setItem: (key, value) => rows.set(key, value), removeItem: key => rows.delete(key) }
  const pending = { action: 'RESET_PASSWORD', targetUserId, operationId, createdAt: 12345 }
  assert.equal(writePendingAccountOperation(storage, 'context-a', { ...pending, password: 'never-persist', payload: { newPassword: 'never-persist' }, message: 'secret' }), true)
  assert.deepEqual(readPendingAccountOperation(storage, 'context-a'), pending)
  assert.doesNotMatch(rows.get('context-a'), /"(?:password|newPassword|payload|message)"|secret|never-persist/i)
  assert.equal(readPendingAccountOperation(storage, 'context-b'), null)
  writePendingAccountOperation(storage, 'context-a', null)
  assert.equal(readPendingAccountOperation(storage, 'context-a'), null)
})

test('invalid or unavailable storage cannot create an accepted operation', () => {
  const storage = { getItem: () => '{broken', setItem: () => { throw new Error('blocked') }, removeItem() {} }
  assert.equal(readPendingAccountOperation(storage, 'key'), null)
  assert.equal(writePendingAccountOperation(storage, 'key', { action: 'RESET_PASSWORD', targetUserId, operationId, createdAt: 12345 }), false)
  assert.equal(writePendingAccountOperation(storage, 'key', { action: 'RESET_PASSWORD', targetUserId: 'bad', operationId, createdAt: 12345 }), false)
})
