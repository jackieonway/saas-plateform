import assert from "node:assert/strict";
import test from "node:test";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import { readFile } from "node:fs/promises";
import { build } from "esbuild";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";

const root = fileURLToPath(new URL("../", import.meta.url));
const output = await build({
  stdin: {
    contents: `export * from './src/pages/system/data-policies/QueryDirectory'; export * from './src/pages/system/users/EffectiveAuthorization'; export * from './src/pages/system/data-policies/PolicyRules'; export * from './src/pages/system/data-policies/QueryWorkspace'; export * from './src/pages/system/data-policies/QueryEndpointManager'; export * from './src/pages/system/data-policies/PlatformQueryDirectory';`,
    resolveDir: root,
  },
  bundle: true,
  write: false,
  platform: "node",
  format: "cjs",
  packages: "external",
  tsconfig: root + "tsconfig.json",
});
const compiled = { exports: {} };
new Function("require", "module", "exports", output.outputFiles[0].text)(
  createRequire(import.meta.url),
  compiled,
  compiled.exports,
);
const {
  QueryDirectory,
  catalogQueries,
  EffectiveAuthorization,
  PolicyRules,
  QueryWorkspace,
} = compiled.exports;
const query = (action) => ({
  name: action === "read" ? "客户列表查询" : "客户详情查询",
  method: "GET",
  path: action === "read" ? "/api/memberships" : "/api/memberships/{id}",
  resource: "customer-member",
  action,
  conditions: ["ORGANIZATION_RELATION"],
  implemented: true,
  configurable: true,
  configurationDrift: false,
  orphaned: false,
});
const catalog = {
  applications: [
    {
      id: "app",
      name: "系统管理",
      code: "system",
      menus: [
        {
          id: "menu",
          parentId: null,
          name: "客户管理",
          path: "/system/customers",
          type: "MENU",
          queries: [query("read"), query("detail")],
        },
        {
          id: "unbound",
          parentId: null,
          name: "平台监控",
          type: "MENU",
          queries: [],
        },
      ],
    },
  ],
};

test("接口固定不误用个人限制，公共策略仍可选择任职部门", () => {
  const rules = [
    {
      resource: "employee-member",
      action: "read",
      allow: {
        anyOf: [
          {
            allOf: [
              {
                type: "DEPARTMENT_RELATION",
                target: "MEMBER_DEPARTMENTS",
                relation: "MEMBER_DEPARTMENTS",
              },
            ],
          },
        ],
      },
    },
  ];
  const app = {
    resources: [
      {
        resource: "employee-member",
        action: "read",
        conditions: ["DEPARTMENT_RELATION"],
      },
    ],
  };
  const props = {
    rules,
    app,
    catalog,
    editable: true,
    fixedPair: true,
    change() {},
  };
  const html = renderToStaticMarkup(createElement(PolicyRules, props));
  assert.match(html, /ASSIGNMENT_DEPARTMENT/);
  assert.doesNotMatch(html, /添加资源|移除资源操作/);
  const personal = renderToStaticMarkup(
    createElement(PolicyRules, { ...props, personal: true }),
  );
  assert.doesNotMatch(personal, /ASSIGNMENT_DEPARTMENT/);
});

test("目录按应用、菜单、查询接口排列，同一菜单的列表和详情有独立键", () => {
  const queries = catalogQueries(catalog);
  assert.equal(queries.length, 2);
  assert.notEqual(queries[0].key, queries[1].key);
  assert.equal(queries[0].menuName, "客户管理");
  const html = renderToStaticMarkup(
    createElement(QueryDirectory, {
      catalog,
      selected: queries[1],
      disabled: false,
      choose() {},
    }),
  );
  assert.match(html, /客户列表查询/);
  assert.match(html, /客户详情查询/);
  assert.match(html, /未接入/);
  assert.equal((html.match(/aria-pressed="true"/g) ?? []).length, 1);
});

test("有效权限显示中文名称和中文依赖，权限编码只作为悬浮提示", () => {
  const app = {
    applicationId: "app",
    expiresAt: new Date(Date.now() + 60000).toISOString(),
    hardBoundary: [],
    version: "v1",
    resources: {},
    functions: {
      read: {
        code: "system:customer",
        label: "客户管理",
        allowed: true,
        roles: ["role"],
        requires: [],
        within_ceiling: true,
        excluded: false,
      },
      write: {
        code: "system:customer:write",
        label: "维护客户成员",
        allowed: true,
        roles: ["role"],
        requires: ["read"],
        within_ceiling: true,
        excluded: false,
      },
    },
  };
  const html = renderToStaticMarkup(
    createElement(EffectiveAuthorization, { applications: [app] }),
  );
  assert.match(html, /客户管理/);
  assert.match(html, /依赖 客户管理/);
  assert.doesNotMatch(html.replace(/title="[^"]*"/g, ""), /system:customer/);
});

test("数据权限工作区提供接口维护入口", async () => {
  const source = await readFile(
    new URL(
      "../src/pages/system/data-policies/QueryWorkspace.tsx",
      import.meta.url,
    ),
    "utf8",
  );
  assert.doesNotMatch(source, /接口维护/);
  assert.doesNotMatch(source, /QueryEndpointManager/);
  const manager = await readFile(
    new URL(
      "../src/pages/system/data-policies/QueryEndpointManager.tsx",
      import.meta.url,
    ),
    "utf8",
  );
  assert.match(manager, /saveQueryEndpoint/);
  assert.match(manager, /维护查询接口/);
  assert.match(manager, /接口契约来自后台注册表/);
  assert.match(manager, /目录登记不会自动生成数据过滤代码/);
  assert.match(manager, /resource: candidate\.resource/);
  assert.match(manager, /action: candidate\.action/);
  assert.doesNotMatch(manager, /value=\{fields\.path\}/);
  assert.doesNotMatch(manager, /value=\{fields\.resource\}/);
  assert.doesNotMatch(manager, /value=\{fields\.action\}/);
  assert.match(manager, /!row\.implemented \|\| !row\.configurable \|\| row\.configurationDrift/);
  assert.match(manager, /!selectedConfigurable/);
  const workspace = await readFile(
    new URL(
      "../src/pages/system/data-policies/QueryWorkspace.tsx",
      import.meta.url,
    ),
    "utf8",
  );
  assert.match(workspace, /query.status !== "DISABLED"/);
  assert.match(workspace, /query.implemented/);
  assert.match(workspace, /query.configurable/);
  assert.match(workspace, /!query.orphaned/);
});


test("平台接口目录提供新增和删除入口", async () => {
  const source = await readFile(new URL("../src/pages/system/data-policies/PlatformQueryDirectory.tsx", import.meta.url), "utf8");
  assert.match(source, /全平台查询接口目录/);
  assert.match(source, /新增接口/);
  assert.match(source, /deleteQueryEndpoint/);
  assert.match(source, /updatePlatformQueryEndpoint/);
  assert.match(source, /维护/);
  assert.match(source, /createQueryEndpoint/);
  assert.match(source, /disabled=\{row\.builtin \|\| !row\.registered\}/);
});
