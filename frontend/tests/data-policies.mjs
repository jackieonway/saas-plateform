import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { fileURLToPath } from 'node:url'
import { readFile } from 'node:fs/promises'
import test from 'node:test'
import { build } from 'esbuild'

const root=fileURLToPath(new URL('../',import.meta.url))
const doubles={
  react:`export const useState=(v)=>globalThis.policyTest.slot(v); export const useRef=(v)=>globalThis.policyTest.ref(v); export const useEffect=(f)=>globalThis.policyTest.effect(f);`,
  '@/stores/auth':`export const useAuthStore=Object.assign(f=>f(globalThis.policyTest.auth),{getState:()=>globalThis.policyTest.auth});`,
  '@/lib/api':`export class ApiError extends Error {constructor(message,code,status){super(message);this.status=status;this.code=code;}} export const api=Object.fromEntries(['get','post','put'].map(method=>[method,(...a)=>globalThis.policyTest.http(method,...a)]));`,
}
const compiled=await build({stdin:{contents:`export * from './src/pages/system/data-policies/usePolicyOperation'; export * from './src/pages/system/data-policies/policy-model'; export * from './src/lib/route-permissions'; export {ApiError} from '@/lib/api';`,resolveDir:root},tsconfig:root+'tsconfig.json',bundle:true,write:false,platform:'node',format:'cjs',packages:'external',plugins:[{name:'policy-fixture',setup(builder){builder.onResolve({filter:/.*/},a=>Object.hasOwn(doubles,a.path)?{path:a.path,namespace:'fixture'}:undefined);builder.onLoad({filter:/.*/,namespace:'fixture'},a=>({contents:doubles[a.path],loader:'js'}))}}]})
const module={exports:{}}
new Function('require','module','exports',compiled.outputFiles[0].text)(createRequire(import.meta.url),module,module.exports)
const {usePolicyOperation,policyScope,conditionTypes,draftError,newCondition,routePermission,ApiError}=module.exports
const id=n=>`019a0000-0000-7000-8000-${String(n).padStart(12,'0')}`
const org=id(1), policy=id(2), app=id(3), pos=id(4), version='a'.repeat(64)
const rule={resource:'employee-member',action:'read',allow:{anyOf:[{allOf:[newCondition('DEPARTMENT_RELATION')]}]}}
const record={id:policy,organization_id:org,application_id:app,name:'组织成员',code:'staff',status:'ENABLED',draft:[rule],draft_version:2,published_version:1,published_name:'成员读取'}
const draft={kind:'draft',target:policy,version,body:{name:'组织成员',code:'staff',rules:[rule]}}
const publish={kind:'publish',target:policy,version,body:{draftVersion:2}}

function mount(storage=new Map()) {
  const slots=[],calls=[]; let index=0,initialized=false,refreshes=0,receipt
  const control={auth:{sessionId:'a',contextKey:'employee',contextEpoch:1,contextSwitching:false},calls,fail:null,late:null,notFound:false,badPreview:false,
    slot(initial){const i=index++; if(!(i in slots)) slots[i]=initial;return [slots[i],v=>{slots[i]=v}]},
    ref(initial){const i=index++;return slots[i]??= {current:initial}},
    effect(f){if(!initialized){initialized=true;f()}},
    async http(method,path,body){
      calls.push({method,path,body})
      if(path==='/api/permission-previews') {
        const {target,kind,request}=body
        const normalized={...request,previewToken:'fixture-only',...(control.badPreview?{draftVersion:999}:{})}
        return {targetId:target,kind:kind.slice(7),version:request.expectedVersion,request:normalized,previewToken:'fixture-only',expiresAt:'2099-01-01T00:00:00Z',impact:{positions:[{id:pos,name:'审核岗'}],positionIds:[pos],memberCount:3,memberCountTruncated:false}}
      }
      if(method==='get') { if(control.notFound) throw new ApiError('暂无回执','NOT_FOUND',404); return receipt }
      assert.equal(storage.size,1,'保存发出前须持久化操作编号')
      receipt={policyId:path.includes('/positions/')?pos:policy,operationId:body.operationId,auditId:3,version,snapshot:{policies:[record],links:[]}}
      if(control.late) await control.late
      if(control.fail!==null) throw new ApiError('提交失败','FAILURE',control.fail)
      return receipt
    }
  }
  globalThis.policyTest=control
  globalThis.sessionStorage={getItem:k=>storage.get(k)??null,setItem:(k,v)=>storage.set(k,v),removeItem:k=>storage.delete(k)}
  const scope=policyScope()
  return {control,storage,get refreshes(){return refreshes}, render(){index=0;return usePolicyOperation(scope,org,async()=>{refreshes++})}}
}
async function prepare(view,intent) {await view.render().preview(intent,'核对策略'); return view.render()}

test('创建、草稿、发布、完整岗位关联只提交规范预览请求',async()=>{
  const view=mount()
  for(const [intent,path,method] of [
    [{...draft,kind:'create',target:org,body:{...draft.body,organizationId:org,applicationId:app}},'/api/data-policies','post'],
    [draft,`/api/data-policies/${policy}/draft`,'put'],[publish,`/api/data-policies/${policy}/publish`,'post'],
    [{kind:'links',version,target:pos,body:{policyIds:[policy]}},`/api/positions/${pos}/data-policies`,'put'],
  ]) {
    const prepared=await prepare(view,intent)
    assert.equal(prepared.review.value.impact.positions[0].name,'审核岗')
    await prepared.save(intent)
    assert.deepEqual(view.control.calls.at(-1),{method,path,body:prepared.review.value.request})
  }
  assert.equal(view.refreshes,4)
})

test('草稿变更后旧预览不能保存，服务端返回不同发布版本也不能确认',async()=>{
  const view=mount()
  await (await prepare(view,publish)).save({...publish,body:{draftVersion:3}})
  assert.match(view.render().message,/重新预览/)
  view.control.badPreview=true
  await prepare(view,publish)
  assert.equal(view.render().review,null)
  assert.equal(view.control.calls.length,2)
})

test('并发冲突重读，未知结果保留原编号且查询404不解除阻塞',async()=>{
  const view=mount()
  view.control.fail=409
  await (await prepare(view,publish)).save(publish)
  assert.equal(view.refreshes,1)
  assert.equal(view.render().review,null)
  assert.equal(view.storage.size,0)
  view.control.fail=0
  await (await prepare(view,publish)).save(publish)
  const pending=view.render().pending
  assert.ok(pending)
  assert.deepEqual(Object.keys(JSON.parse([...view.storage.values()][0])).sort(),['kind','operationId','target'])
  const before=view.control.calls.length
  await prepare(view,draft)
  assert.equal(view.control.calls.length,before)
  view.control.notFound=true
  await view.render().recover()
  assert.equal(view.render().pending.operationId,pending.operationId)
  view.control.notFound=false
  await view.render().recover()
  assert.equal(view.render().pending,null)
  assert.equal(view.storage.size,0)
  assert.equal(view.control.calls.filter(c=>c.path.endsWith('/publish')).length,2)
})

test('切换会话或身份代际后的迟到回执不刷新新界面',async()=>{
  for(const next of [{sessionId:'b'},{contextKey:'new-org'},{contextEpoch:2}]) {
    const view=mount()
    const op=await prepare(view,publish)
    let release
    view.control.late=new Promise(r=>{release=r})
    const saving=op.save(publish)
    Object.assign(view.control.auth,next)
    release(); await saving
    assert.equal(view.refreshes,0)
  }
})

test('客户与外部资源不出现未登记的部门条件，空条件组不能保存',()=>{
  const external={resources:[{resource:'employee-member',action:'read',conditions:['ORGANIZATION_RELATION','UNKNOWN']}]}
  assert.deepEqual(conditionTypes(external.resources[0].conditions),['ORGANIZATION_RELATION'])
  assert.match(draftError([rule],external),/已登记/)
  assert.match(draftError([{...rule,allow:{anyOf:[{allOf:[]}]}}],external),/不能为空/)
  assert.equal(draftError([],external),null)
})

test('菜单采用独立读取权限，岗位页承载关联，角色页没有策略编辑',async()=>{
  assert.equal(routePermission('/system/data-policies'),'system:data-policy:read')
  assert.equal(routePermission('/system/data-grants'),undefined)
  const read=path=>readFile(new URL(`../src/pages/system/${path}`,import.meta.url),'utf8')
  assert.match(await read('positions/PositionsPage.tsx'),/canReadPolicies.*PositionPolicies/)
  assert.doesNotMatch(await read('roles/RolesPage.tsx'),/PositionPolicies|dataPoliciesApi/)
})

test('新建组织条件默认包含下级，显式本级策略仍可保留',()=>{
  assert.deepEqual(newCondition('ORGANIZATION_RELATION'),{type:'ORGANIZATION_RELATION',relation:'CURRENT_ORG_SUBTREE'})
  const app={resources:[{resource:'employee-member',action:'read',conditions:['ORGANIZATION_RELATION']}]}
  const explicit={resource:'employee-member',action:'read',allow:{anyOf:[{allOf:[{type:'ORGANIZATION_RELATION',relation:'CURRENT_ORG'}]}]}}
  assert.equal(draftError([explicit],app),null)
  assert.equal(explicit.allow.anyOf[0].allOf[0].relation,'CURRENT_ORG')
})
