# 平台文档

以下为当前源码及全新数据库基线的文档入口；单项标注历史或缺口的内容须先核实。旧升级链、迁移台账、阶段验收与历史环境记录不作为当前运行说明。

> 本索引是平台仓库内部的技术文档目录。跨项目的分类目录、需求与设计合并稿、变更记录与缺口清单见工作区[文档中心](../../../docs/README.md)的[平台分册](../../../docs/01-平台/README.md)。

## 初始化与部署

- [全新安装与数据库边界](fresh-installation.md)
- [架构与数据归属](../README.md#架构与数据归属)
- [开发](development.md)、[部署](deployment.md)、[已有 Nginx](deployment.md#使用已有宿主机-nginx-部署)
- [SSO 唯一登录](sso-only.md)、[身份角色与权限交接](../ops/identity-deployment/README.md)
- [工具链与验证](development.md#工具链与验证基线)

## 身份、授权与业务

- [成员与访问控制](organization-and-delegation.md#成员身份与会话)
- [组织层级与授权委派](organization-and-delegation.md)
- [成员关系存储与隔离验证](member-relation-management.md#成员关系存储)
- [成员关联管理 API](member-relation-management.md)
- [当前成员与管理边界检查](permission-checks.md)：现存前端脚本与验证范围
- [平台权限隔离集成验证](permission-checks.md#平台权限隔离集成验证)：历史流程，部分脚本缺失，不可直接执行
- [平台权限候选核验与回退](permission-checks.md#平台权限候选核验正式发布与回退)：历史参考，含已移除的数据权限规则及缺失脚本

- [SSO 登录保护](sso-only.md#sso-登录保护)、[统一 OAuth/OIDC 与客户端管理](oauth-issuance.md)
- [应用授权合同](application-authorization-contract.md)
- [组织目录](application-authorization-contract.md#应用受控组织目录)
- [管理审计](management-audit.md)、[通知协议](realtime-protocol.md)

## 应用交付与运维

- [微应用接入](micro-application-onboarding.md)
- [环境 URL](environment-url-entries.md)、[资源代理](environment-url-entries.md#url-微应用静态代理)
- [独立业务交付](micro-application-onboarding.md#独立业务应用接入与交付)
- [版本保留](deployment.md#升级回退与版本保留)
- [管理 CLI](../tools/platform-admin/README.md)
- [运维工具](#运维工具)
- [统一身份隔离恢复](../ops/identity-recovery/README.md)
- [私有服务接口索引](private-service-interfaces.md)：当前路由、源码及合同缺口

## 证据边界

本索引只提供当前操作指南、配置和可执行入口。设计台账与阶段报告保留用于追溯，不列为当前版本验收结论。发布候选应针对当时完整源码重新构建，并独立记录数据库、HTTPS、浏览器、标准客户端及清理结果。

## 运维工具

当前运维内容覆盖数据库权限、监控、备份和恢复。系统从[全新基线](fresh-installation.md)安装；旧 UUID 搬迁、预览库冻结、成员收缩和阶段台账工具已退役。

- [身份数据库 owner/ACL](../ops/identity-deployment/README.md)：共享平台库中的账号与业务权限隔离。
- [监控](../ops/monitoring/README.md)：探针、指标、告警和受限运维入口。
- [快照备份与核验](../ops/recovery/README.md)：平台／门店／工单三库的加密归档、远端完整性和年龄核验；通用 restore 已关闭。
- [身份感知恢复](../ops/identity-recovery/README.md)：共享认证库与客户门户库的唯一 canonical 恢复流程，包含最新 deny 见证、隔离与 gate；不直接恢复门店／工单业务库。

运维必须指定实际数据库、角色、来源和凭据，记录当前 schema/二进制/配置版本。数据库 readiness、在线身份 proof 和业务授权分别验证，不能用本地投影代替不可用的认证中心。

工具只处理明确范围的资源；凭据不写日志、命令行、业务清单或提交文件。删除数据、停止服务和清理资源遵守工作区 AGENTS.md 及用户的本次授权。
