import assert from 'node:assert/strict'
import test from 'node:test'
import {readFileSync} from 'node:fs'
import {fileURLToPath} from 'node:url'
import path from 'node:path'

const root=fileURLToPath(new URL('../',import.meta.url))
const read=name=>readFileSync(path.join(root,name),'utf8')
const api=read('src/api/customer-responsibility.ts')
const dialog=read('src/pages/system/users/CustomerResponsibilityDialog.tsx')
const directory=read('src/pages/system/users/MembershipDirectory.tsx')
const page=read('src/pages/system/users/UsersPage.tsx')

test('客户负责人 API 使用严格 UUIDv7 与非负整数版本，并拒绝未知字段漂移',()=>{
 assert.match(api,/isUuidV7/)
 assert.match(api,/z\.number\(\)\.int\(\)\.nonnegative\(\)/)
 assert.match(api,/\/api\/customer-members\/\$\{id\.parse\(customerMembershipId\)\}\/responsibility/)
 assert.match(api,/responsibleMembershipId:\s*change\.responsibleMembershipId/)
 assert.match(api,/expectedVersion:\s*change\.expectedVersion/)
 assert.match(api,/result\.version\s*===\s*change\.expectedVersion\s*\+\s*1/)
 assert.equal(/version:\s*z\.string\(\)/.test(api),false,'版本是后端 i64 数字，不能当作哈希字符串')
})

test('负责人对话框只检索启用员工成员并要求变更原因与显式选择',()=>{
 assert.match(dialog,/memberType:\s*"EMPLOYEE",\s*status:\s*"ENABLED"/)
 assert.match(dialog,/aria-label="检索负责员工"/)
 assert.match(dialog,/data-testid="selected-responsible-id"/)
 assert.match(dialog,/if\s*\(!reason\.trim\(\)\)\s*\{\s*setError\("请填写变更原因"\)/)
 assert.match(dialog,/confirm|确认转派/)
 assert.match(dialog,/撤销当前负责人/)
 assert.match(dialog,/void state\.refetch\(\)/,'保存失败须重新读取版本，不能沿用过期乐观锁')
})

test('客户成员操作仅在客户目录且具备写权限时展示负责人入口',()=>{
 assert.match(directory,/memberType === "CUSTOMER" && !!onManageResponsibility/)
 assert.match(directory,/permissions\.data\.permissions\.includes\("system:customer:write"\)/)
 assert.match(directory,/member\.memberType === "CUSTOMER" && member\.status === "ENABLED" && canManageResponsibility/)
 assert.match(page,/CustomerResponsibilityDialog/)
 assert.match(page,/onManageResponsibility=\{memberType === "CUSTOMER" \? setResponsibilityCustomer : undefined\}/)
})
