import assert from "node:assert/strict";
import test from "node:test";
import { build } from "esbuild";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";

const root=fileURLToPath(new URL("../",import.meta.url));
const result=await build({stdin:{contents:"export * from './src/pages/system/data-policies/menu-picker-tree'; export * from './src/pages/system/data-policies/organization-tree'; export * from './src/pages/system/data-policies/query-navigation'; export { navigationMenuTree } from './src/lib/navigation-menu-tree'; export { filterTree } from './src/components/EntityTreePicker';",resolveDir:root},bundle:true,write:false,platform:"node",format:"cjs",packages:"external",tsconfig:root+"tsconfig.json"});
const compiled={exports:{}};
new Function("require","module","exports",result.outputFiles[0].text)(createRequire(import.meta.url),compiled,compiled.exports);
const {policyOrganizationTree,filterTree,navigationPolicyCatalog,navigationMenuTree,queryMenuPickerTree}=compiled.exports;
const org=(id,tenantId,parentId,name)=>({id,tenantId,parentId,name,path:name,tenantName:tenantId==="t1"?"租户甲":"租户乙"});

test("接口所属菜单保留目录层级和后台顺序，只允许选择页面菜单，搜索保留祖先",()=>{
  const tree=queryMenuPickerTree([
    {id:"employee",parentId:"users",name:"员工管理",type:"MENU"},
    {id:"dashboard",parentId:null,name:"仪表盘",type:"MENU"},
    {id:"users",parentId:null,name:"用户与角色",type:"DIR"},
    {id:"roles",parentId:"users",name:"角色管理",type:"MENU"},
  ]);
  assert.deepEqual(tree.map(n=>n.id),["dashboard","users"]);
  assert.equal(tree[1].selectable,false);
  assert.deepEqual(tree[1].children.map(n=>n.id),["employee","roles"]);
  assert.equal(tree[1].children[0].selectable,true);
  const filtered=filterTree(tree,"员工");
  assert.equal(filtered[0].name,"用户与角色");
  assert.equal(filtered[0].children[0].id,"employee");
});

test("未排序的组织按租户ID与实际parentId归树，同名组织分别保留",()=>{
  const tree=policyOrganizationTree([org("leaf","t1","branch","门店"),org("root2","t2",null,"总部"),org("branch","t1","root","分公司"),org("root","t1",null,"总部")]);
  assert.equal(tree.length,2);
  const tenant=tree.find(n=>n.id==="tenant:t1");
  assert.equal(tenant.selectable,false);
  assert.equal(tenant.children[0].id,"root");
  assert.equal(tenant.children[0].children[0].children[0].id,"leaf");
  assert.equal(tree.find(n=>n.id==="tenant:t2").children[0].id,"root2");
});

test("没有祖先元数据时不猜测父组织，也不把跨租户parentId接入另一租户",()=>{
  const tree=policyOrganizationTree([org("branch","t1","hidden","分公司"),org("root","t2",null,"总部"),org("leaf","t1","root","门店")]);
  assert.deepEqual(tree[0].children.map(n=>n.id),["branch","leaf"]);
  assert.equal(tree[1].children[0].children.length,0);
});

test("仅门店可读时补齐不可选祖先，保留真实门店ID与搜索路径",()=>{
  const leaf={...org("store","t1","branch","浦东门店"),organizationAncestors:[
    {id:"root",parentId:null,name:"总部"},
    {id:"company",parentId:"root",name:"子公司"},
    {id:"branch",parentId:"company",name:"分公司"},
    {id:"store",parentId:"branch",name:"浦东门店"},
  ]};
  const tree=filterTree(policyOrganizationTree([leaf]),"浦东");
  let node=tree[0];
  const names=[];
  while(node){names.push(node.name);assert.equal(node.selectable,node.id==="store");node=node.children[0];}
  assert.deepEqual(names,["租户甲","总部","子公司","分公司","浦东门店"]);
  assert.equal(tree[0].children[0].id,"ancestor:t1:root");
});

test("搜索门店保留租户、总部与分公司祖先，排除不匹配租户",()=>{
  const tree=policyOrganizationTree([org("root","t1",null,"总部"),org("branch","t1","root","分公司"),org("leaf","t1","branch","门店"),org("other","t2",null,"总部")]);
  const filtered=filterTree(tree,"门店");
  assert.equal(filtered.length,1);
  assert.equal(filtered[0].children[0].children[0].children[0].id,"leaf");
});

test("查询目录与侧边栏使用同一菜单层级、名称与顺序，隐藏及平台专属菜单不混入",()=>{
  const item=(id,title,path,permission,extra={})=>({id,title,path,permission,parentId:null,type:"MENU",visible:true,sortOrder:0,icon:null,...extra});
  const menus=[item("dashboard","仪表盘","/dashboard","dashboard:view"),
    item("org-group","组织机构",null,null,{type:"DIR",children:[item("org","组织管理","/system/organizations","system:organization",{parentId:"org-group"}),item("tenants","租户管理","/system/tenants","system:tenant",{parentId:"org-group"})]}),
    item("users","员工管理","/system/users","system:user"),
    item("hidden","隐藏目录",null,null,{type:"DIR",visible:false,children:[item("hidden-user","隐藏员工","/system/users","system:user",{parentId:"hidden"})]})];
  const policy={profile:{applications:[{id:"app",code:"system",basePath:"/system"}]},switching:false,permissions:{status:"success",data:{permissions:["dashboard:view","system:organization","system:user"],roles:[]}},applicationMenus:[{applicationId:"app",status:"success",data:menus}]};
  const queries=[{name:"员工列表",method:"GET",path:"/api/memberships",resource:"employee-member",action:"read"}];
  const catalog={applications:[{id:"app",name:"系统管理",menus:[{id:"tenants",name:"租户管理",parentId:"org-group",type:"MENU",queries:[]},{id:"users",name:"错误旧名称",parentId:null,type:"MENU",queries},{id:"injected",name:"未授权菜单",parentId:null,type:"MENU",queries}]}]};
  const sidebar=navigationMenuTree(menus,policy);
  const projected=navigationPolicyCatalog(catalog,policy);
  const flatten=nodes=>nodes.flatMap(n=>[n,...flatten(n.children??[])]);
  assert.deepEqual(projected.applications[0].menus.map(m=>m.id),flatten(sidebar).map(m=>m.id));
  assert.deepEqual(projected.applications[0].menus.map(m=>m.name),flatten(sidebar).map(m=>m.title));
  assert.deepEqual(projected.applications[0].menus.find(m=>m.id==="users").queries,queries);
  assert.ok(!projected.applications[0].menus.some(m=>["tenants","hidden","hidden-user","injected"].includes(m.id)));
  assert.equal(projected.applications[0].menus.find(m=>m.id==="org").parentId,"org-group");
});

test("导航证据未成功时查询目录保持空，不回退到完整管理目录",()=>{
  const catalog={applications:[{id:"app",name:"系统管理",menus:[]}]};
  assert.deepEqual(navigationPolicyCatalog(catalog,{applicationMenus:[{applicationId:"app",status:"error"}]}).applications,[]);
});
