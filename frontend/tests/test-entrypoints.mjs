import assert from 'node:assert/strict'
import test from 'node:test'
import {readFileSync, readdirSync, existsSync} from 'node:fs'
import {fileURLToPath} from 'node:url'
import path from 'node:path'

const root=fileURLToPath(new URL('../',import.meta.url))
const scripts=JSON.parse(readFileSync(path.join(root,'package.json'),'utf8')).scripts
test('所有维护中的测试脚本均引用存在的文件',()=>{
 for(const [name,command] of Object.entries(scripts)) for(const entry of command.split(/\s+/).filter(p=>p.endsWith('.mjs'))) assert.ok(existsSync(path.join(root,entry)),`${name}: ${entry}`)
})
test('默认门禁包含所有本地单元测试且不自动启动浏览器集成',()=>{
 const entries=scripts.test.split(/\s+/)
 for(const name of readdirSync(path.join(root,'tests')).filter(n=>n.endsWith('.mjs')&&!n.includes('browser')&&!n.includes('fixture'))) assert.ok(entries.includes(`tests/${name}`),`未纳入默认测试：${name}`)
 assert.equal(entries.some(n=>n.includes('browser')),false)
})
