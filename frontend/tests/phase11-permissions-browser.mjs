// Real platform Router + task-owned PostgreSQL. Only transport/session selection is test-owned.
import assert from 'node:assert/strict'
import {createServer} from 'node:http'
import {spawn,execFileSync} from 'node:child_process'
import {mkdtemp,readFile,readdir,rm,writeFile,mkdir} from 'node:fs/promises'
import {tmpdir} from 'node:os'
import path from 'node:path'
import {fileURLToPath} from 'node:url'
import {build} from 'esbuild'
const readOwned=()=>JSON.parse(execFileSync('wsl',['-e','python3','-c',"from pathlib import Path; print(Path('/tmp/phase11-live-bridge.json').read_text())"],{encoding:'utf8',windowsHide:true}))
const owned=readOwned();assert.ok(owned.port>0)
const upstream=`http://127.0.0.1:${owned.port}`
const root=fileURLToPath(new URL('../',import.meta.url)),temporary=await mkdtemp(path.join(tmpdir(),'saas-phase11-browser-'))
const chrome=process.env.CHROME_PATH??'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe'
const results=[],pending=new Map(),calls=[];let processChrome,server,socket,serial=0,passed=false
const pause=ms=>new Promise(r=>setTimeout(r,ms))
try {
 const seams={
  '@/stores/auth':`import {create} from 'zustand';export const useAuthStore=create(()=>({sessionId:'owned-phase11',contextKey:'root',contextEpoch:1,currentApplicationId:'${owned.app}',contextSwitching:false,identity:{membershipId:'${owned.members[0]}'}}));window.chooseActor=actor=>useAuthStore.setState(s=>({contextKey:actor,contextEpoch:s.contextEpoch+1,identity:{membershipId:actor==='b'?'${owned.members[1]}':actor==='child'?'${owned.members[2]}':'${owned.members[0]}'}}));`,
  '@/hooks/use-auth-data':`import {useQuery} from '@tanstack/react-query';import {useAuthStore} from '@/stores/auth';import {api} from '@/lib/api';export const usePermissionsQuery=()=>{const actor=useAuthStore(s=>s.contextKey);return useQuery({queryKey:['live-permissions',actor],queryFn:()=>api.get('/api/auth/permissions?applicationId=${owned.app}'),retry:false})};`,
  '@/lib/api':`import {useAuthStore} from '@/stores/auth';export class ApiError extends Error{constructor(message,code,status){super(message);this.code=code;this.status=status;}}export const asArray=(value,key)=>Array.isArray(value)?value:key&&Array.isArray(value?.[key])?value[key]:[];export const asPage=(value,page=1,size=10)=>Array.isArray(value)?{records:value,total:value.length,page:1,size:value.length||size}:value&&typeof value==='object'&&'records' in value?{records:Array.isArray(value.records)?value.records:[],total:value.total??0,page:value.page??page,size:value.size??size}:{records:[],total:0,page,size};export const api=Object.fromEntries(['get','post','put','delete'].map(method=>[method,async(url,body)=>{const response=await fetch(url,{method:method.toUpperCase(),headers:{'Content-Type':'application/json','x-phase11-actor':useAuthStore.getState().contextKey},...(method==='get'?{}:{body:JSON.stringify(body)}),...(method==='get'&&body?.signal?{signal:body.signal}:{})});const value=await response.json();if(!response.ok)throw new ApiError(value.message,'LIVE_BACKEND',response.status);return value}]));`,
 }
 const entry=`import React from 'react';import {createRoot} from 'react-dom/client';import {QueryClient,QueryClientProvider} from '@tanstack/react-query';import {MemoryRouter} from 'react-router-dom';import {useAuthStore} from '@/stores/auth';import {MemberCustomizationWorkspace} from './src/pages/system/users/MemberCustomizationsDialog';import {MembershipDirectory} from './src/pages/system/users/MembershipDirectory';function App(){const actor=useAuthStore(s=>s.contextKey),epoch=useAuthStore(s=>s.contextEpoch);return <main className="mx-auto max-w-7xl space-y-4 p-4"><h1>Phase11 · 真实平台与隔离数据库权限闭环</h1><nav className="flex gap-4">{[['root','平台管理员'],['a','普通员工甲'],['b','普通员工乙'],['child','甲的子组织身份']].map(([id,name])=><button key={id} onClick={()=>window.chooseActor(id)}>{name}</button>)}</nav><p>当前测试身份：{actor}</p>{actor==='root'?<MemberCustomizationWorkspace key={epoch} target={{tenantId:'${owned.tenant}',organizationId:'${owned.org}',membershipId:'${owned.members[0]}'}} onSaved={()=>{}}/>:<MembershipDirectory key={epoch} memberType="EMPLOYEE" onManageEmployee={()=>{throw Error('ordinary employee cannot open management')}}/>}</main>}createRoot(document.getElementById('root')).render(<MemoryRouter><QueryClientProvider client={new QueryClient({defaultOptions:{queries:{retry:false}}})}><App/></QueryClientProvider></MemoryRouter>);`
 const bundled=await build({stdin:{contents:entry,resolveDir:root,loader:'tsx'},bundle:true,write:false,platform:'browser',format:'iife',jsx:'automatic',tsconfig:path.join(root,'tsconfig.json'),define:{'process.env.NODE_ENV':'"production"'},plugins:[{name:'live-transport',setup(b){b.onResolve({filter:/.*/},a=>Object.hasOwn(seams,a.path)?{path:a.path,namespace:'live'}:undefined);b.onLoad({filter:/.*/,namespace:'live'},a=>({contents:seams[a.path],resolveDir:root,loader:'js'}))}}]})
 const assets=path.join(root,'dist/assets'),cssName=(await readdir(assets)).find(n=>/^index-.*\.css$/.test(n));assert.ok(cssName)
 server=createServer(async(req,res)=>{
  try {
   if(req.url==='/favicon.ico'){res.writeHead(204);res.end();return}
   if(req.url==='/bundle.js'){res.setHeader('Content-Type','text/javascript');res.end(bundled.outputFiles[0].text);return}
   if(req.url==='/style.css'){res.setHeader('Content-Type','text/css');res.end(await readFile(path.join(assets,cssName)));return}
   if(req.url.endsWith('.woff2')){res.end(await readFile(path.join(assets,path.basename(req.url))));return}
   if(req.url==='/'){res.setHeader('Content-Type','text/html; charset=utf-8');res.end('<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/style.css"></head><body><div id="root"></div><script src="/bundle.js"></script></body></html>');return}
   const actor=req.headers['x-phase11-actor'];assert.ok(Object.hasOwn(owned.tokens,actor),'unknown actor')
   let body='';for await(const c of req)body+=c
   const r=await fetch(upstream+req.url,{method:req.method,headers:{'Authorization':`Bearer ${owned.tokens[actor]}`,'Content-Type':'application/json'},...(req.method==='GET'?{}:{body})});const bytes=await r.text();const safe=JSON.parse(bytes);calls.push({actor,path:req.url,method:req.method,status:r.status,version:safe.version,revision:safe.revision,auditId:safe.auditId});res.writeHead(r.status,{'Content-Type':'application/json'});res.end(bytes)
  }catch(e){res.writeHead(500,{'Content-Type':'application/json'});res.end(JSON.stringify({message:e.message}))}
 })
 await new Promise(r=>server.listen(0,'127.0.0.1',r));const port=server.address().port
 processChrome=spawn(chrome,['--headless=new','--disable-gpu','--no-first-run','--no-default-browser-check',`--user-data-dir=${temporary}`,'--remote-debugging-pipe','about:blank'],{windowsHide:true,stdio:['ignore','ignore','ignore','pipe','pipe']})
 const until=async(fn,label,timeout=12000)=>{const end=Date.now()+timeout;while(Date.now()<end){if(await fn())return;await pause(100)}throw new Error(`timeout: ${label}`)}
 let buffer='',sessionId
 socket={readyState:1,send:message=>processChrome.stdio[3].write(message+'\0'),close:()=>{}}
 processChrome.stdio[4].on('data',chunk=>{buffer+=chunk.toString();let end;while((end=buffer.indexOf('\0'))>=0){const m=JSON.parse(buffer.slice(0,end));buffer=buffer.slice(end+1);if(m.id){const p=pending.get(m.id);pending.delete(m.id);if(p){clearTimeout(p.timer);if(m.error)p.reject(new Error(JSON.stringify(m.error)));else p.resolve(m.result)}}}})
 const send=(method,params={})=>new Promise((resolve,reject)=>{const n=++serial;const timer=setTimeout(()=>{pending.delete(n);reject(new Error('CDP timeout '+method))},15000);pending.set(n,{resolve,reject,timer});socket.send(JSON.stringify({id:n,method,params,...(!/^(Browser|Target)\./.test(method)&&sessionId?{sessionId}:{})}))})
 await send('Browser.getVersion')
 const created=await send('Target.createTarget',{url:'about:blank'});sessionId=(await send('Target.attachToTarget',{targetId:created.targetId,flatten:true})).sessionId
 const evaluate=async expression=>{const result=await send('Runtime.evaluate',{expression,returnByValue:true,awaitPromise:true,userGesture:true});if(result.exceptionDetails)throw new Error(JSON.stringify(result.exceptionDetails));return result.result.value}
 const text=()=>evaluate('document.body.innerText')
 const waitText=label=>until(async()=>(await text()).includes(label),label)
 const click=label=>evaluate(`(()=>{const b=[...document.querySelectorAll('button')].find(b=>b.textContent.trim()===${JSON.stringify(label)});if(!b||b.disabled)throw Error('button unavailable '+${JSON.stringify(label)});b.click()})()`)
 const input=async(selector,value)=>{await evaluate(`(()=>{const e=document.querySelector(${JSON.stringify(selector)});if(!e)throw Error('input absent');e.focus();e.select()})()`);await send('Input.insertText',{text:value})}
 const select=(selector,value)=>evaluate(`(()=>{const e=document.querySelector(${JSON.stringify(selector)});if(!e||e.disabled)throw Error('select unavailable');e.value=${JSON.stringify(value)};e.dispatchEvent(new Event('change',{bubbles:true}))})()`)
 await send('Page.enable');await send('Runtime.enable');await send('Emulation.setDeviceMetricsOverride',{width:1360,height:1100,deviceScaleFactor:1,mobile:false});await send('Page.navigate',{url:`http://127.0.0.1:${port}/`})

 const rows=()=>evaluate("[...document.querySelectorAll('tr[data-membership-id]')].map(e=>e.dataset.membershipId)")
 await waitText('变更原因')
 await click('普通员工甲');await until(async()=>(await rows()).length>=3,'ordinary employee baseline')
 const baseline=await rows();assert.ok(baseline.includes(owned.members[0])&&baseline.includes(owned.members[1])&&baseline.includes(owned.members[2]))
 assert.equal(await evaluate("[...document.querySelectorAll('button')].some(b=>b.textContent.includes('个人收缩 / 有效权限'))"),false)
 results.push('真实员工目录基线与管理入口最小权限')
 await click('平台管理员');await waitText('变更原因')
  await select('select[aria-label="新增数据限制"]',JSON.stringify(['employee-member','read']));await until(async()=>await evaluate("(()=>{const e=[...document.querySelectorAll('label')].find(e=>e.textContent.includes('完全关闭此查询接口'));return !!e?.querySelector('input')})()"),'disabled option available');await evaluate("(()=>{const e=[...document.querySelectorAll('label')].find(e=>e.textContent.includes('完全关闭此查询接口'));const input=e.querySelector('input');if(!input)throw Error('disabled option absent');input.click()})()")
 await input('#customization-reason','阶段11真实浏览器关闭员工目录');await click('预览完整变更');await waitText('保存后实际结果');await click('确认保存已预览内容');await waitText('个人收缩已保存')
 await click('普通员工甲');await waitText('暂无员工成员');assert.deepEqual(await rows(),[])
 await click('普通员工乙');await until(async()=>(await rows()).length===baseline.length,'unrestricted peer');assert.deepEqual(new Set(await rows()),new Set(baseline))
 results.push('管理员实际PUT后甲目录为空，公共同角色岗位的乙仍保留原可见集合')
 await click('甲的子组织身份');await until(()=>Promise.resolve(calls.some(c=>c.actor==='child'&&c.path.startsWith('/api/memberships?')&&c.status===403)),'child request rejected');assert.deepEqual(await rows(),[])
 results.push('同账号切换子组织身份不携带根成员权限和旧目录')
 await click('平台管理员');await waitText('变更原因');await click('恢复该成员全部继承');await input('#customization-reason','阶段11真实浏览器恢复继承');await click('预览完整变更');await waitText('保存后实际结果');await click('确认保存已预览内容');await waitText('个人收缩已保存')
 await click('普通员工甲');await until(async()=>(await rows()).length===baseline.length,'restored employee');assert.deepEqual(new Set(await rows()),new Set(baseline))
 results.push('恢复继承经真实委派复核，普通成员页面立即读取恢复结果')
 await until(()=>Promise.resolve(calls.some(c=>c.actor==='a'&&c.path==='/api/memberships/capabilities'&&c.status===200)),'ordinary capabilities proven');await until(async()=>!(await text()).includes('尚未确认服务端成员生命周期能力'),'capabilities rendered');
 const reports=path.resolve(root,'../../docs/权限实施记录');await mkdir(reports,{recursive:true});const shot=await send('Page.captureScreenshot',{format:'png'});await writeFile(path.join(reports,'阶段11_普通员工真实目录.png'),Buffer.from(shot.data,'base64'))
 assert.equal(calls.filter(c=>c.method==='PUT'&&c.path.endsWith('/customizations')&&c.status===200).length,2)
 assert.ok(calls.some(c=>c.actor==='child'&&c.path.startsWith('/api/memberships?')&&c.status===403))
 passed=true;console.log(JSON.stringify({status:'PASS',checks:results,successfulPuts:2,authorizationReceipts:calls.filter(c=>c.method==='PUT'&&c.path.endsWith('/customizations')&&c.status===200).map(({version,revision,auditId})=>({version,revision,auditId})),backend:'real Axum Router + owned PostgreSQL'},null,2))
} finally {
 if(processChrome&&!processChrome.killed){processChrome.kill();await Promise.race([new Promise(r=>processChrome.once('exit',r)),pause(5000)])}
 for(const p of pending.values()){clearTimeout(p.timer)}
 if(server)await new Promise(r=>server.close(r))
 await rm(temporary,{recursive:true,force:true,maxRetries:10,retryDelay:300})
 execFileSync('wsl',['-e','python3','-c',`from pathlib import Path; Path('/tmp/phase11-live-browser.done').write_text('${passed?'PASS':'FAIL'}')`],{windowsHide:true})
}
