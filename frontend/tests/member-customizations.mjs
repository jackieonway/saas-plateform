import test from 'node:test'
import assert from 'node:assert/strict'
import {build} from 'esbuild'
import {createRequire} from 'node:module'
import {fileURLToPath} from 'node:url'
import {fixture,target,otherTarget,app,external,permission,id,restriction} from './member-customizations-fixture.mjs'
const doubles={
 react:'export const useState=(...a)=>globalThis.phase10.hooks.state(...a);export const useRef=(...a)=>globalThis.phase10.hooks.ref(...a);export const useEffect=(...a)=>globalThis.phase10.hooks.effect(...a);',
 '@/stores/auth':'export const useAuthStore=Object.assign(f=>f(globalThis.phase10.auth),{getState:()=>globalThis.phase10.auth});',
 '@/lib/api':`export class ApiError extends Error{constructor(message,code,status){super(message);this.status=status;this.code=code;}}export const api=Object.fromEntries(['get','post','put'].map(method=>[method,async(path,body)=>{try{return await globalThis.phase10.owner.http(method,path,method==='get'?undefined:body)}catch(e){throw new ApiError(e.message,'FIXTURE',e.status)}}]));`,
}
const output=await build({stdin:{contents:"export * from './src/api/member-customizations';export * from './src/pages/system/users/useMemberCustomizations';",resolveDir:fileURLToPath(new URL('../',import.meta.url))},bundle:true,write:false,platform:'node',format:'cjs',packages:'external',tsconfig:fileURLToPath(new URL('../tsconfig.json',import.meta.url)),plugins:[{name:'owned',setup(b){b.onResolve({filter:/.*/},a=>Object.hasOwn(doubles,a.path)?{path:a.path,namespace:'owned'}:undefined);b.onLoad({filter:/.*/,namespace:'owned'},a=>({contents:doubles[a.path],loader:'js'}))}}]})
const m={exports:{}};new Function('require','module','exports',output.outputFiles[0].text)(createRequire(import.meta.url),m,m.exports)
const {memberCustomizationsApi:api,customizationConfiguration,configurationKey,useMemberCustomizations}=m.exports
const flush=()=>new Promise(r=>setImmediate(r))
function mount(owner=fixture(),storage=new Map()) {
 const slots=[],cleanups=[];let cursor=0,saved=0
 const auth={sessionId:'owned-session',contextKey:'owned-identity',contextEpoch:1,currentApplicationId:app,contextSwitching:false}
 const hooks={state(v){const i=cursor++;if(!(i in slots))slots[i]=typeof v==='function'?v():v;return[slots[i],v=>slots[i]=v]},ref(v){const i=cursor++;return slots[i]??={current:v}},effect(fn){const i=cursor++;if(!(i in slots)){slots[i]=true;cleanups.push(fn())}}}
 globalThis.phase10={owner,auth,hooks};globalThis.sessionStorage={getItem:k=>storage.get(k)??null,setItem:(k,v)=>storage.set(k,v),removeItem:k=>storage.delete(k)}
 return{owner,auth,storage,get saved(){return saved},render(){cursor=0;return useMemberCustomizations(target,()=>saved++)},unmount(){cleanups.forEach(f=>f?.())}}
}
async function loaded(owner){const v=mount(owner);v.render();await flush();return v}
async function prepare(v,config){v.render().update(config);v.render().setReason('核对个人收缩');await v.render().preview();assert.ok(v.render().review);return v.render()}

test('完整配置拒绝缺失集合、缺失null字段，disabled与空retain/exclude逐字保留',()=>{
 assert.equal(customizationConfiguration.safeParse({functionExclusions:[]}).success,false)
 assert.equal(customizationConfiguration.safeParse({dataRestrictions:[]}).success,false)
 assert.equal(customizationConfiguration.safeParse({functionExclusions:[],dataRestrictions:[{applicationId:app,resource:'employee-member',action:'read',disabled:true}]}).success,false)
 const c={functionExclusions:[],dataRestrictions:[{...restriction(),retain:{anyOf:[]},exclude:{anyOf:[]}}]}
 assert.deepEqual(customizationConfiguration.parse(c),c)
})
test('通知发布限制使用独立操作键并从服务端目录读取条件',async()=>{
 const owner=fixture();mount(owner)
 const state=await api.read(target)
 const notification=state.catalog.applications.find(a=>a.id===app).resources.find(r=>r.resource==='notification')
 assert.deepEqual(notification,{resource:'notification',action:'publish',conditions:['ORGANIZATION_RELATION','ORGANIZATION_SET']})
 const value={functionExclusions:[],dataRestrictions:[{...restriction(),resource:'notification',action:'publish'}]}
 assert.deepEqual(customizationConfiguration.parse(value),value)
 assert.equal(customizationConfiguration.safeParse({...value,dataRestrictions:[{...value.dataRestrictions[0],action:'read'}]}).success,false)
 assert.equal(customizationConfiguration.safeParse({...value,dataRestrictions:[{...restriction(),action:'publish'}]}).success,false)
 const http=owner.http
 owner.http=async(...args)=>{const value=await http(...args);delete value.catalog.applications[0].resources;return value}
 await assert.rejects(api.read(target),/响应不完整/)
})
test('完整读取及规范请求保存保留其他应用，并隔离同角色岗位的两个成员',async()=>{
 const owner=fixture();mount(owner);const employeeTarget={organizationId:target.organizationId,membershipId:target.membershipId};assert.deepEqual((await api.read(employeeTarget)).target,target);owner.configurations.get(target.membershipId).functionExclusions.push({applicationId:external,permissionId:id(61)})
 const v=await loaded(owner);const draft=structuredClone(v.render().draft);draft.functionExclusions.push({applicationId:app,permissionId:permission});draft.dataRestrictions.push(restriction())
 await prepare(v,draft);const request=structuredClone(v.render().review.request);await v.render().save()
 assert.deepEqual(owner.calls.find(c=>c.method==='put').body,request)
 assert.equal(owner.configurations.get(otherTarget.membershipId).functionExclusions.length,0)
 assert.equal(owner.configurations.get(target.membershipId).functionExclusions.length,2)
 assert.equal(v.saved,1);assert.equal(v.storage.size,0)
})
test('服务端规范预览不能偷偷改变完整集合或目标，未知版本与过期拒绝',async()=>{
 const owner=fixture();mount(owner);owner.badPreview=true
 await assert.rejects(api.preview(target,{functionExclusions:[],dataRestrictions:[restriction()]},owner.state(target.membershipId).version,id(100),'原因'))
 const http=owner.http;owner.http=async(...args)=>({...await http(...args),target:otherTarget})
 await assert.rejects(api.read(target))
 owner.http=async(...args)=>({...await http(...args),contractVersion:'platform-effective-authorization/99'})
 await assert.rejects(api.effective(target))
})
test('只恢复个人继承经预览受403委派拒绝，公共配置不修改',async()=>{
 const owner=fixture();owner.configurations.get(target.membershipId).functionExclusions=[{applicationId:app,permissionId:permission}];owner.denyRestore=true
 const v=await loaded(owner);v.render().update({functionExclusions:[],dataRestrictions:[]});v.render().setReason('恢复继承');await v.render().preview()
 assert.equal(v.render().review,null);assert.match(v.render().notice,/可委派/);assert.equal(owner.calls.some(c=>c.method==='put'),false)
})
test('保存后响应丢失时保留原编号、404不解除冻结、成功回执才恢复',async()=>{
 const owner=fixture(),v=await loaded(owner);await prepare(v,{functionExclusions:[],dataRestrictions:[restriction()]});owner.failSave=503;await v.render().save()
 const operation=v.render().pending;assert.ok(operation);assert.equal(v.storage.size,1)
 await v.render().preview();assert.equal(owner.calls.filter(c=>c.method==='put').length,1)
 owner.noReceipt=true;await v.render().recover();assert.equal(v.render().pending,operation)
 owner.noReceipt=false;await v.render().recover();assert.equal(v.render().pending,null);assert.equal(v.storage.size,0);assert.equal(v.saved,1)
})
test('冲突重新完整读取且不重发，已过期预览不能保存',async()=>{
 const v=await loaded();await prepare(v,{functionExclusions:[],dataRestrictions:[restriction()]});v.owner.failSave=409;await v.render().save();assert.equal(v.render().review,null);assert.equal(v.storage.size,0)
 await prepare(v,{functionExclusions:[],dataRestrictions:[restriction()]});v.render().review.expiresAt='2020-01-01T00:00:00Z';await v.render().save();assert.equal(v.owner.calls.filter(c=>c.method==='put').length,1)
})
test('身份、应用或成员寿命切换后，迟到预览不能覆盖新上下文',async()=>{
 for(const change of [a=>a.contextEpoch++,a=>a.currentApplicationId=external,a=>a.contextSwitching=true]){
  const v=await loaded();v.render().update({functionExclusions:[],dataRestrictions:[restriction()]});v.render().setReason('收缩');let release;v.owner.delay=new Promise(r=>release=r);const work=v.render().preview();change(v.auth);release();await work;assert.equal(v.render().review,null)
 }
})
test('无来源的限制保持完整快照，新增来源不清除排除；只排除与retain区别保留',async()=>{
 const owner=fixture();owner.dormant=true;owner.configurations.get(target.membershipId).dataRestrictions=[restriction()]
 const v=await loaded(owner);assert.equal(v.render().state.sourceStatus.dataRestrictions[0].dormant,true);owner.dormant=false;await v.render().reload()
 assert.equal(v.render().draft.dataRestrictions[0].disabled,true);assert.equal(v.render().state.sourceStatus.dataRestrictions[0].dormant,false)
 const before=configurationKey(v.render().draft);v.render().update({functionExclusions:[],dataRestrictions:[]});assert.notEqual(configurationKey(v.render().draft),before)
})
