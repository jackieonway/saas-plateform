import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { fileURLToPath } from 'node:url'
import test from 'node:test'
import { build } from 'esbuild'

const output = await build({
  entryPoints: [fileURLToPath(new URL('../src/pages/system/users/membership-model.ts', import.meta.url))],
  bundle: true, write: false, platform: 'node', format: 'cjs', packages: 'external',
  tsconfig: fileURLToPath(new URL('../tsconfig.json', import.meta.url)),
})
const compiled = { exports: {} }
new Function('require', 'module', 'exports', output.outputFiles[0].text)(createRequire(import.meta.url), compiled, compiled.exports)
const {
  parseMembershipCapabilities, parseMembershipRecord, parseMembershipPage,
  membershipWriteBlockedReason, buildMembershipStatusChange, buildMembershipDelete,
  buildIdentityTransition, currentEmployeeMutationBlockedReason,
  canonicalCreateMembershipBody,
} = compiled.exports

const employeeId = '019a0000-0000-7000-8000-000000000001'
const customerId = '019a0000-0000-7000-8000-000000000002'
const userId = '019a0000-0000-7000-8000-000000000003'
const organizationId = '019a0000-0000-7000-8000-000000000004'
const employee = {
  id: employeeId, userId, organizationId, memberType: 'EMPLOYEE', status: 'ENABLED',
  username: 'member-account', realName: '测试员工', phone: '13800000001', email: 'member@example.test',
  identityVersion: 2, departmentId: null, position: '店员', updatedAt: '2026-11-13T10:00:00Z',
}
const customer = { ...employee, id: customerId, realName: '测试客户', memberType: 'CUSTOMER', position: '' }
const capabilities = {
  lifecycleEnabled: true, customerMembershipsEnabled: true, dualMembershipsEnabled: true,
  employee: { canRead: true, canWrite: true }, customer: { canRead: true, canWrite: true },
  canAssignRoles: false, canManageAccount: false, canResetPassword: false,
}
const toCustomer = {
  mode: 'replaceIdentity', memberType: 'CUSTOMER', reason: '离职后保留客户身份',
  target: null, accountBindingConfirmed: true, bindingSource: '管理员核验账号归属',
}
const toEmployee = { mode: 'replaceIdentity', memberType: 'EMPLOYEE', reason: '入职建立员工身份', target: null }

test('member creation rejects retired department and position write fields', () => {
  const base = { userId, organizationId, memberType: 'EMPLOYEE', reason: '创建员工' }
  assert.deepEqual(canonicalCreateMembershipBody(base), { ...base })
  assert.throws(() => canonicalCreateMembershipBody({ ...base, departmentId: employee.departmentId }), /数据无效/)
  assert.throws(() => canonicalCreateMembershipBody({ ...base, position: '店员' }), /数据无效/)
})

test('capabilities keep employee, customer, role assignment and global account actions separate', () => {
  const parsed = parseMembershipCapabilities({ ...capabilities,
    employee: { canRead: false, canWrite: false }, customer: { canRead: true, canWrite: true },
  })
  assert.deepEqual(parsed.employee, { canRead: false, canWrite: false })
  assert.deepEqual(parsed.customer, { canRead: true, canWrite: true })
  assert.equal(parsed.canAssignRoles, false)
  assert.equal(parsed.canManageAccount, false)
  assert.equal(parsed.canResetPassword, false)
  assert.throws(() => parseMembershipCapabilities({ ...capabilities, employee: { canRead: true, canWrite: 'true' } }), /权限响应无效/)
  const incomplete = { ...capabilities }
  delete incomplete.canResetPassword
  assert.throws(() => parseMembershipCapabilities(incomplete), /数据无效/)
})

test('a readable member type does not imply write access or authorize another member type', () => {
  const customerOnly = { ...capabilities, employee: { canRead: true, canWrite: false } }
  assert.match(membershipWriteBlockedReason(customerOnly, 'status', 'EMPLOYEE'), /没有员工/)
  assert.equal(membershipWriteBlockedReason(customerOnly, 'status', 'CUSTOMER'), null)
  assert.match(membershipWriteBlockedReason(customerOnly, 'delete'), /明确.*成员类型/)
  assert.match(membershipWriteBlockedReason(undefined, 'status', 'CUSTOMER'), /尚未确认/)
})

test('status and deletion check the source membership type and preserve its identity version', () => {
  const customerOnly = { ...capabilities, employee: { canRead: true, canWrite: false } }
  for (const mutate of [
    (row, gates) => buildMembershipStatusChange(row, 'DISABLED', '暂停此成员资格', gates),
    (row, gates) => buildMembershipDelete(row, '删除此成员关系', gates),
  ]) {
    assert.throws(() => mutate(employee, customerOnly), /没有员工成员维护权限/)
    const request = mutate(customer, customerOnly)
    assert.equal(request.expectedIdentityVersion, customer.identityVersion)
    assert.equal(Object.hasOwn(request, 'userId'), false)
  }
  const employeeOnly = { ...capabilities, customer: { canRead: true, canWrite: false } }
  assert.throws(() => buildMembershipStatusChange(customer, 'DISABLED', '暂停客户', employeeOnly), /没有客户/)
  assert.throws(() => buildMembershipDelete(customer, '删除客户', employeeOnly), /没有客户/)
})

test('cross-type replacement requires both source and target maintenance permissions', () => {
  const noEmployeeWrite = { ...capabilities, employee: { canRead: true, canWrite: false } }
  const noCustomerWrite = { ...capabilities, customer: { canRead: true, canWrite: false } }
  assert.throws(() => buildIdentityTransition(employee, toCustomer, noEmployeeWrite), /没有员工/)
  assert.throws(() => buildIdentityTransition(employee, toCustomer, noCustomerWrite), /没有客户/)
  assert.throws(() => buildIdentityTransition(customer, toEmployee, noEmployeeWrite), /没有员工/)
  assert.throws(() => buildIdentityTransition(customer, toEmployee, noCustomerWrite), /没有客户/)
  assert.equal(buildIdentityTransition(employee, toCustomer, capabilities).memberType, 'CUSTOMER')
  assert.equal(buildIdentityTransition(customer, toEmployee, capabilities).memberType, 'EMPLOYEE')
})

test('closing customer creation does not block replacing an existing customer with an employee', () => {
  const gates = { ...capabilities, customerMembershipsEnabled: false }
  assert.equal(buildIdentityTransition(customer, toEmployee, gates).memberType, 'EMPLOYEE')
  assert.throws(() => buildIdentityTransition(employee, toCustomer, gates), /尚未开放客户身份创建/)
})

test('the logged-in employee cannot disable, delete or replace its own membership', () => {
  assert.match(currentEmployeeMutationBlockedReason(employee, employeeId), /当前登录使用的员工身份/)
  assert.throws(() => buildMembershipStatusChange(employee, 'DISABLED', '暂停身份', capabilities, employeeId), /不能自行启停/)
  assert.throws(() => buildMembershipDelete(employee, '删除身份', capabilities, employeeId), /不能自行启停/)
  assert.throws(() => buildIdentityTransition(employee, toCustomer, capabilities, employeeId), /不能自行启停/)
  assert.equal(currentEmployeeMutationBlockedReason(customer, employeeId), null)
  assert.equal(buildMembershipStatusChange(customer, 'DISABLED', '暂停客户身份', capabilities, employeeId).status, 'DISABLED')
})

test('member parsing keeps names and contact details for display and rejects mismatched DTOs', () => {
  const parsed = parseMembershipRecord(employee)
  assert.equal(parsed.username, employee.username)
  assert.equal(parsed.realName, employee.realName)
  assert.equal(parsed.phone, employee.phone)
  assert.equal(parsed.email, employee.email)
  const emptyContacts = { ...employee, realName: '', phone: '', email: '' }
  assert.equal(parseMembershipRecord(emptyContacts).email, '')
  for (const key of ['username', 'realName', 'phone', 'email']) {
    assert.throws(() => parseMembershipRecord({ ...employee, [key]: null }), /数据无效/)
    const missing = { ...employee }
    delete missing[key]
    assert.throws(() => parseMembershipRecord(missing), /数据无效/)
  }
  assert.throws(() => parseMembershipRecord({ ...customer, position: '店员' }), /客户身份不得携带/)
})

test('member list parsing retains independent same-account identities and rejects duplicate memberships', () => {
  const page = parseMembershipPage({ records: [employee, customer], total: 2, page: 1, size: 10 })
  assert.equal(page.records.length, 2)
  assert.equal(page.records[0].userId, page.records[1].userId)
  assert.notEqual(page.records[0].id, page.records[1].id)
  assert.throws(() => parseMembershipPage({ records: [employee, employee], total: 2, page: 1, size: 10 }), /数据无效/)
})
