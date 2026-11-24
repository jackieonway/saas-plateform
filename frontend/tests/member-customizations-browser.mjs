// Real Chromium + real React controls, against an explicit isolated HTTP fixture.
// Proves UI/transport behavior only; backend authorization has separate owned-PG tests.
import assert from 'node:assert/strict'
import {createServer} from 'node:http'
import {spawn} from 'node:child_process'
import {mkdtemp,readFile,readdir,rm,writeFile,mkdir} from 'node:fs/promises'
import {tmpdir} from 'node:os'
import path from 'node:path'
import {fileURLToPath} from 'node:url'
import {build} from 'esbuild'
import {fixture,target,otherTarget,app,external,permission,id} from './member-customizations-fixture.mjs'

const root=fileURLToPath(new URL('../',import.meta.url)),owner=fixture(),temporary=await mkdtemp(path.join(tmpdir(),'saas-phase10-browser-'))
const chrome=process.env.CHROME_PATH??'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe'
const results=[],pending=new Map();let processChrome,server,socket,serial=0,release
const pause=ms=>new Promise(r=>setTimeout(r,ms))
owner.configurations.get(target.membershipId).functionExclusions=[{applicationId:external,permissionId:id(61)}]
try {
 const seams={
  '@/stores/auth':`import {create} from 'zustand';export const useAuthStore=create(()=>({sessionId:'owned-browser',contextKey:'owned-member',contextEpoch:1,currentApplicationId:'${app}',contextSwitching:false}));window.phase10Switch=()=>useAuthStore.setState({contextEpoch:useAuthStore.getState().contextEpoch+1});`,
  '@/hooks/use-auth-data':`export const usePermissionsQuery=()=>({isSuccess:true,data:{permissions:['system:member-customization:read','system:member-customization:write','system:effective-authorization:read','system:data-policy:read','system:audit']}});`,
  '@/lib/api':`export class ApiError extends Error{constructor(message,code,status){super(message);this.code=code;this.status=status;}}export const api=Object.fromEntries(['get','post','put'].map(method=>[method,async(url,body)=>{const response=await fetch(url,{method:method.toUpperCase(),headers:{'Content-Type':'application/json'},...(method==='get'?{}:{body:JSON.stringify(body)}),...(method==='get'&&body?.signal?{signal:body.signal}:{})});const value=await response.json();if(!response.ok)throw new ApiError(value.message,'OWNED_FIXTURE',response.status);return value}]));`,
 }
 const bundled=await build({stdin:{contents:`import React from 'react';import {createRoot} from 'react-dom/client';import {QueryClient,QueryClientProvider} from '@tanstack/react-query';import {MemoryRouter} from 'react-router-dom';import {useAuthStore} from '@/stores/auth';import {MemberCustomizationWorkspace} from './src/pages/system/users/MemberCustomizationsDialog';import DataPoliciesPage from './src/pages/system/data-policies/DataPoliciesPage';function App(){const [member,setMember]=React.useState('${target.membershipId}');const [mode,setMode]=React.useState('editor');const epoch=useAuthStore(s=>s.contextEpoch);return <main className="mx-auto max-w-7xl space-y-4 p-4"><h1 className="text-xl font-semibold">成员个人权限 · 隔离交互验收</h1><p className="text-sm">共用角色与岗位：审核岗 / 成员查看。此页面仅为显式测试夹具。</p><nav className="flex gap-3"><button onClick={()=>{setMode('editor');setMember('${target.membershipId}')}}>编辑成员甲</button><button onClick={()=>{setMode('editor');setMember('${otherTarget.membershipId}')}}>编辑成员乙</button><button onClick={()=>setMode('policies')}>打开数据权限菜单</button></nav>{mode==='editor'?<MemberCustomizationWorkspace key={member+epoch} target={{tenantId:'${target.tenantId}',organizationId:'${target.organizationId}',membershipId:member}} onSaved={()=>{}}/>:<DataPoliciesPage/>}</main>}createRoot(document.getElementById('root')).render(<MemoryRouter><QueryClientProvider client={new QueryClient({defaultOptions:{queries:{retry:false}}})}><App/></QueryClientProvider></MemoryRouter>);`,resolveDir:root,loader:'tsx'},bundle:true,write:false,platform:'browser',format:'iife',jsx:'automatic',tsconfig:path.join(root,'tsconfig.json'),define:{'process.env.NODE_ENV':'"production"'},plugins:[{name:'owned-browser-seams',setup(b){b.onResolve({filter:/.*/},a=>Object.hasOwn(seams,a.path)?{path:a.path,namespace:'owned-browser'}:undefined);b.onLoad({filter:/.*/,namespace:'owned-browser'},a=>({contents:seams[a.path],resolveDir:root,loader:'js'}))}}]})
 const assets=path.join(root,'dist/assets'),cssName=(await readdir(assets)).find(n=>/^index-.*\.css$/.test(n));assert.ok(cssName,'run npm run build first')
 server=createServer(async(req,res)=>{
  try {
   if(req.url==='/favicon.ico'){res.writeHead(204);res.end();return}
   if(req.url==='/bundle.js'){res.setHeader('Content-Type','text/javascript');res.end(bundled.outputFiles[0].text);return}
   if(req.url==='/style.css'){res.setHeader('Content-Type','text/css');res.end(await readFile(path.join(assets,cssName)));return}
   if(req.url.endsWith('.woff2')){res.end(await readFile(path.join(assets,path.basename(req.url))));return}
   if(req.url==='/'){res.setHeader('Content-Type','text/html; charset=utf-8');res.end('<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/style.css"><title>Phase10 isolated fixture</title></head><body><div id="root"></div><script src="/bundle.js"></script></body></html>');return}
   let raw='';for await(const chunk of req)raw+=chunk
   const body=raw?JSON.parse(raw):undefined
   if(req.url==='/__control'){
    if(body.delay){owner.delay=new Promise(r=>release=r)}
    if(body.release){release?.();owner.delay=null}
    for(const key of ['failSave','noReceipt','denyRestore','dormant'])if(key in body)owner[key]=body[key]
    res.setHeader('Content-Type','application/json');res.end('{}');return
   }
   const value=await owner.http(req.method.toLowerCase(),req.url,body);res.setHeader('Content-Type','application/json');res.end(JSON.stringify(value))
  }catch(error){res.writeHead(error.status??500,{'Content-Type':'application/json'});res.end(JSON.stringify({message:error.message}))}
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
 const control=value=>evaluate(`fetch('/__control',{method:'POST',body:${JSON.stringify(JSON.stringify(value))}}).then(r=>r.json())`)
 await send('Page.enable');await send('Runtime.enable');await send('Emulation.setDeviceMetricsOverride',{width:1360,height:1100,deviceScaleFactor:1,mobile:false});await send('Page.navigate',{url:`http://127.0.0.1:${port}/`})
 await waitText('审核岗');await waitText('变更原因');await waitText('硬边界裁剪');assert.match(await text(),/仓配中心 \/ 收货组/)
 await evaluate(`document.querySelector('input[aria-label="排除 system:user"]').click()`)
 await select('select[aria-label="新增数据限制"]','employee-member')
 await evaluate(`([...document.querySelectorAll('label')].find(e=>e.textContent.includes('disabled：完全关闭'))).querySelector('input').click()`)
 await input('#customization-reason','成员甲个人收缩');await click('预览完整变更');await waitText('保存后实际结果');await click('确认保存已预览内容');await waitText('个人收缩已保存')
 assert.equal(owner.configurations.get(target.membershipId).dataRestrictions[0].disabled,true);assert.equal(owner.configurations.get(target.membershipId).functionExclusions.length,2);assert.equal(owner.configurations.get(otherTarget.membershipId).functionExclusions.length,0);results.push('完整PUT保留其他应用；同角色同岗位两成员隔离')
 await click('编辑成员乙');await waitText('变更原因');assert.equal(await evaluate(`document.querySelector('input[aria-label="排除 system:user"]').checked`),false)
 await click('编辑成员甲');await waitText('已排除：');await control({dormant:true});await click('重新完整读取');await waitText('休眠');assert.equal(owner.configurations.get(target.membershipId).dataRestrictions.length,1);await control({dormant:false});await click('重新完整读取');await waitText('公共并集：1 条任职来源');results.push('无来源休眠不删除，恢复来源仍受个人收缩')
 await click('恢复该成员全部继承');await input('#customization-reason','恢复继承委派验证');await control({denyRestore:true});await click('预览完整变更');await waitText('恢复后的功能超出操作者可委派权限');await control({denyRestore:false});results.push('恢复继承403原样呈现，不发送保存')
 await control({failSave:503});await click('预览完整变更');await waitText('可能恢复 / 增加权限');await click('确认保存已预览内容');await waitText('原操作结果未确认');await control({noReceipt:true});await click('查询原操作');await waitText('不代表未执行');await control({noReceipt:false,failSave:null});await click('查询原操作');await waitText('原操作已确认成功');assert.equal(owner.configurations.get(target.membershipId).dataRestrictions.length,0);results.push('空数组清空；结果未知只查询，404不解冻，回执确认后恢复')
 await evaluate(`document.querySelector('input[aria-label="排除 system:user"]').click()`);await input('#customization-reason','不应跨应用保留的草稿')
 await select('label select',external);await waitText('固定消费者不支持个人数据条件');assert.equal(await evaluate(`document.querySelector('select[aria-label="新增数据限制"]')===null`),true)
 await select('label select',app);assert.equal(await evaluate(`document.querySelector('input[aria-label="排除 system:user"]').checked`),false);assert.equal(await evaluate(`document.querySelector('#customization-reason').value`),'');results.push('切换应用清理草稿，固定消费者不展示数据编辑能力')
 await evaluate(`document.querySelector('input[aria-label="排除 system:user"]').click()`);await input('#customization-reason','迟到响应隔离');await control({delay:true});await click('预览完整变更');await evaluate('window.phase10Switch()');await control({release:true});await waitText('变更原因');assert.equal(await evaluate(`document.querySelector('[aria-label="个人收缩变更预览"]')===null`),true);results.push('身份代际切换后迟到预览不能覆盖新目标')
 await click('打开数据权限菜单');await click('成员有效权限');await input('input[aria-label="目标租户 ID"]',target.tenantId);await input('input[aria-label="目标组织 ID"]',target.organizationId);await input('input[aria-label="目标成员 ID"]',target.membershipId);await click('查询有效权限');await waitText('审核岗');results.push('数据权限菜单的精确成员有效结果与来源路径可查询')
 await click('编辑成员甲');await waitText('变更原因');const reports=path.resolve(root,'../../docs/权限实施记录');await mkdir(reports,{recursive:true})
 await send('Runtime.evaluate',{expression:'window.scrollTo(0,0)'})
 const wide=await send('Page.captureScreenshot',{format:'png'});await writeFile(path.join(reports,'阶段10_个人收缩_桌面.png'),Buffer.from(wide.data,'base64'))
 await send('Emulation.setDeviceMetricsOverride',{width:390,height:900,deviceScaleFactor:1,mobile:true});await pause(200);assert.equal(await evaluate('document.documentElement.scrollWidth<=innerWidth'),true,'mobile horizontal overflow')
 const narrow=await send('Page.captureScreenshot',{format:'png'});await writeFile(path.join(reports,'阶段10_个人收缩_移动.png'),Buffer.from(narrow.data,'base64'));results.push('桌面与390px窄屏布局、真实控件与页面截图检查')
 console.log(JSON.stringify({status:'PASS',checks:results,httpPuts:owner.calls.filter(c=>c.method==='put').length},null,2))
} finally {
 release?.()
 if(socket?.readyState===WebSocket.OPEN){socket.send(JSON.stringify({id:++serial,method:'Browser.close'}));await pause(500)}
 socket?.close()
 if(processChrome&&!processChrome.killed){processChrome.kill();await Promise.race([new Promise(r=>processChrome.once('exit',r)),pause(5000)])}
 if(server)await new Promise(r=>server.close(r))
 await rm(temporary,{recursive:true,force:true,maxRetries:10,retryDelay:300})
}
