WITH RECURSIVE orgs AS (
 SELECT id,parent_id,tenant_id,name,org_path(id) AS path FROM organizations WHERE id=$2 AND tenant_id=$3
 UNION SELECT o.id,o.parent_id,o.tenant_id,o.name,org_path(o.id) FROM organizations o JOIN orgs p ON o.parent_id=p.id WHERE o.tenant_id=$3
), depts AS (
 SELECT id,parent_id,name,name::text AS path FROM departments WHERE organization_id=$2 AND parent_id IS NULL
 UNION SELECT d.id,d.parent_id,d.name,p.path || ' / ' || d.name FROM departments d JOIN depts p ON d.parent_id=p.id WHERE d.organization_id=$2
), apps AS (
 SELECT a.id,a.name,a.code FROM applications a WHERE a.status='ENABLED'
 AND EXISTS(SELECT 1 FROM organization_applications oa WHERE oa.application_id=a.id AND oa.organization_id=$2)
)
SELECT jsonb_build_object(
 'tenant', (SELECT jsonb_build_object('id',id,'name',name) FROM tenants WHERE id=$3),
 'organization', (SELECT jsonb_build_object('id',id,'name',name,'path',org_path(id)) FROM organizations WHERE id=$2),
 'member', (SELECT jsonb_build_object('id',m.id,'username',u.username,'realName',u.real_name) FROM users u JOIN memberships m ON m.user_id=u.id WHERE m.id=$1),
 'counts', jsonb_build_object(
  'departments',(SELECT count(*) FROM membership_departments m WHERE membership_id=$1 AND status='ENABLED' AND valid_from<=statement_timestamp() AND (valid_until IS NULL OR valid_until>statement_timestamp()) AND department_chain_enabled(department_id)),
  'positions',(SELECT count(*) FROM membership_position_assignments m JOIN positions p ON p.id=m.position_id WHERE membership_id=$1 AND m.status='ENABLED' AND p.status='ENABLED' AND valid_from<=statement_timestamp() AND (valid_until IS NULL OR valid_until>statement_timestamp()) AND (department_id IS NULL OR department_chain_enabled(department_id))),
  'roles',(SELECT count(*) FROM membership_roles m JOIN roles r ON r.id=m.role_id WHERE membership_id=$1 AND m.status='ENABLED' AND r.status='ENABLED' AND valid_from<=statement_timestamp() AND (valid_until IS NULL OR valid_until>statement_timestamp()))),
 'applications', COALESCE((SELECT jsonb_agg(jsonb_build_object('id',a.id,'name',a.name,'code',a.code,'native',a.code='system',
   'functions',COALESCE((SELECT jsonb_agg(jsonb_build_object('id',p.id,'code',p.code,'label',COALESCE((SELECT m.title FROM menus m WHERE m.application_id=p.application_id AND m.permission=p.code AND m.type IN ('MENU','BUTTON') ORDER BY (m.type='BUTTON'),m.sort_order,m.id LIMIT 1),p.code)) ORDER BY p.code,p.id) FROM application_permissions p WHERE p.application_id=a.id AND p.status='ENABLED'),'[]'::jsonb),
   'unsupportedReason',CASE WHEN a.code='system' THEN NULL ELSE '固定消费者不支持个人数据条件；仅可编辑规范功能排除' END) ORDER BY a.id) FROM apps a),'[]'::jsonb),
 'departments',COALESCE((SELECT jsonb_agg(jsonb_build_object('id',id,'name',name,'path',path) ORDER BY path,id) FROM depts),'[]'::jsonb),
 'organizationOptions',COALESCE((SELECT jsonb_agg(jsonb_build_object('id',id,'name',name,'path',path) ORDER BY path,id) FROM orgs),'[]'::jsonb),
 'positions',COALESCE((SELECT jsonb_agg(jsonb_build_object('id',id,'name',name) ORDER BY id) FROM positions WHERE organization_id=$2),'[]'::jsonb),
 'policies',COALESCE((SELECT jsonb_agg(jsonb_build_object('id',p.id,'name',COALESCE(r.name,p.name)) ORDER BY p.id) FROM data_policies p LEFT JOIN data_policy_revisions r ON r.policy_id=p.id AND r.version=p.published_version WHERE p.organization_id=$2),'[]'::jsonb))
