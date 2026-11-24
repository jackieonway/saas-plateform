// Explicit test-only HTTP owner. Never imported by production routes.
export const id = n => `019a0000-0000-7000-8000-${String(n).padStart(12,'0')}`
export const target = {tenantId:id(1),organizationId:id(2),membershipId:id(3)}
export const otherTarget = {...target,membershipId:id(4)}
export const app = id(7), external = id(8), permission = id(60)
export const empty = () => ({functionExclusions:[],dataRestrictions:[]})
export const restriction = () => ({applicationId:app,resource:'employee-member',action:'read',disabled:true,retain:null,exclude:null})
export function fixture() {
 const configurations=new Map([[target.membershipId,empty()],[otherTarget.membershipId,empty()]])
 const revisions=new Map(),operations=new Map(),calls=[]
 const control={configurations,revisions,operations,calls,failSave:null,noReceipt:false,badPreview:false,dormant:false,denyRestore:false,delay:null}
 const catalog={member:{id:target.membershipId,username:'test.member',realName:'测试成员'},tenant:{id:target.tenantId,name:'测试租户'},organization:{id:target.organizationId,name:'仓配中心',path:'总部 / 仓配中心'},counts:{departments:2,positions:1,roles:1},applications:[{id:app,name:'平台',code:'platform',native:true,functions:[{id:permission,code:'system:user'}],unsupportedReason:null},{id:external,name:'固定外部应用',code:'external',native:false,functions:[{id:id(61),code:'external:view'}],unsupportedReason:'固定消费者不支持个人数据条件；仅可编辑规范功能排除'}],departments:[{id:id(10),name:'收货组',path:'仓配中心 / 收货组'}],organizationOptions:[{id:target.organizationId,name:'仓配中心',path:'总部 / 仓配中心'}],positions:[{id:id(30),name:'审核岗'}],policies:[{id:id(40),name:'成员查看'}]}
  for (const application of catalog.applications) application.resources = application.native ? [
    ...['employee-member','customer-member'].flatMap(resource => ['read','detail'].map(action => ({resource,action,conditions:resource==='employee-member'?['ORGANIZATION_RELATION','ORGANIZATION_SET','DEPARTMENT_RELATION','DEPARTMENT_SET','SUBJECT_RELATION']:['ORGANIZATION_RELATION','ORGANIZATION_SET','SUBJECT_RELATION']}))),
    {resource:'notification',action:'publish',conditions:['ORGANIZATION_RELATION','ORGANIZATION_SET']},
  ] : []
  const deadline=()=>new Date(Date.now()+180000).toISOString()
 const t=membershipId=>({...target,membershipId})
 const version=member=>String(((revisions.get(member)??0)+1)*2+(control.dormant?1:0)).padStart(64,'0')
 function effective(member,config) {
  const data=config.dataRestrictions.find(r=>r.applicationId===app)
  const excluded=config.functionExclusions.some(f=>f.applicationId===app&&f.permissionId===permission)
  return {contractVersion:'platform-effective-authorization/1',applicationId:app,target:t(member),version:version(member),expiresAt:deadline(),functions:{[permission]:{code:'system:user',roles:control.dormant?[]:[id(50)],within_ceiling:true,excluded,requires:[],allowed:!excluded&&!control.dormant}},hardBoundary:[target.organizationId],resources:{'employee-member':{read:{sources:control.dormant?[]:[{assignment:id(20),position:id(30),department:id(10),policy:id(40),revision:1,predicate:[[{Organizations:[target.organizationId]},{Departments:[id(10)]}]],rule:{resource:'employee-member',action:'read',allow:{anyOf:[{allOf:[{type:'ORGANIZATION_RELATION',relation:'CURRENT_ORG'}]}]}}}],disabled:data?.disabled??false,retain:data?.retain===null||!data?.retain?null:[],exclude:data?.exclude===null||!data?.exclude?null:[]}}}}
 }
 function state(member) {
  const configuration=structuredClone(configurations.get(member)??empty())
  return {target:t(member),version:version(member),revision:revisions.get(member)??0,configuration,canManage:true,readOnlyReason:null,catalog:structuredClone(catalog),sourceStatus:{basis:'CANDIDATE_SOURCES',functionExclusions:configuration.functionExclusions.map(f=>({...f,dormant:control.dormant,retired:false})),dataRestrictions:configuration.dataRestrictions.map(r=>({applicationId:r.applicationId,resource:r.resource,action:r.action,dormant:control.dormant}))},capabilities:{structuralPreview:true,effectiveImpact:true,onlineWrite:true},limits:{functionExclusions:128,dataRestrictions:128}}
 }
 control.state=state
 control.http=async(method,path,body)=>{
  calls.push({method,path,body:structuredClone(body)})
  if(control.delay) await control.delay
  if(path==='/api/data-policies/catalog')return {organizations:[{...catalog.organization,tenantId:target.tenantId,tenantName:catalog.tenant.name,parentId:null}]}
  if(path.startsWith('/api/data-policies/catalog?'))return {organizationId:target.organizationId,applications:catalog.applications.map(a=>({...a,resources:[],publishable:a.native})),departments:catalog.departments,organizationOptions:catalog.organizationOptions,canPublish:false}
  if(path.startsWith('/api/data-policies?'))return {target:{organizationId:target.organizationId},version:version(target.membershipId),records:[],total:0,offset:0,canManage:false}
  if(path.startsWith('/api/permission-operations/')) {
   const result=operations.get(path.split('/').at(-1)); if(control.noReceipt||!result) throw Object.assign(new Error('尚无回执'),{status:404}); return structuredClone(result)
  }
  const member=path.match(/\/memberships\/([^/]+)\//)?.[1]
  if(!configurations.has(member))throw Object.assign(new Error('目标成员不存在'),{status:404})
  if(path.endsWith('/effective-authorization'))return {contractVersion:'platform-effective-authorization/1',target:t(member),applications:[effective(member,configurations.get(member))]}
  if(method==='get')return state(member)
  if(!Array.isArray(body.functionExclusions)||!Array.isArray(body.dataRestrictions))throw Object.assign(new Error('完整集合缺失'),{status:400})
  if(body.expectedVersion!==version(member))throw Object.assign(new Error('版本冲突'),{status:409})
  const after={functionExclusions:body.functionExclusions,dataRestrictions:body.dataRestrictions}
  if(control.denyRestore&&after.functionExclusions.length<configurations.get(member).functionExclusions.length)throw Object.assign(new Error('恢复后的功能超出操作者可委派权限'),{status:403})
  if(method==='post') {
   const before=structuredClone(configurations.get(member)),mayExpand=after.functionExclusions.length<before.functionExclusions.length||after.dataRestrictions.length<before.dataRestrictions.length
   const result={target:t(member),version:version(member),before,after:structuredClone(after),changes:{},mayExpand,effectiveImpact:{status:'AVAILABLE',before:[effective(member,before)],after:[effective(member,after)]},canSave:true,request:{...structuredClone(body),previewToken:'owned-preview'},previewToken:'owned-preview',expiresAt:deadline()}
   if(control.badPreview)result.request.dataRestrictions=[]
   return result
  }
  if(!body.previewToken)throw Object.assign(new Error('缺少预览'),{status:400})
  if(control.failSave===409||control.failSave===403)throw Object.assign(new Error('保存被拒绝'),{status:control.failSave})
  configurations.set(member,structuredClone(after));revisions.set(member,(revisions.get(member)??0)+1)
  const receipt={...state(member),operationId:body.operationId,auditId:7}
  operations.set(body.operationId,structuredClone(receipt))
  if(control.failSave)throw Object.assign(new Error('提交后响应丢失'),{status:control.failSave})
  return receipt
 }
 return control
}
