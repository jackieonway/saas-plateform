WITH RECURSIVE
clock AS (SELECT statement_timestamp() AS at),
identity AS (
 SELECT s.id, o.organization_type, (o.parent_id IS NULL AND root.n=1) AS tenant_root,
        (t.is_platform AND o.parent_id IS NULL AND root.n=1) AS platform_root,
        LEAST(s.expires_at,b.expires_at,c.expires_at,t.expires_at,org_chain_expires_at(o.id),
          authorization_identity_deadline(b.user_id,b.global_session_id,b.oidc_grant_id)) AS deadline
 FROM platform_sessions s JOIN bff_sessions b ON b.id=s.bff_session_id
 JOIN console_browsers c ON c.id=b.browser_id
 JOIN organizations o ON o.id=s.organization_id JOIN tenants t ON t.id=o.tenant_id
 CROSS JOIN LATERAL (SELECT count(*) n FROM organizations WHERE tenant_id=t.id AND parent_id IS NULL) root
 WHERE s.id=$7 AND s.user_id=$1 AND s.tenant_id=$2 AND s.organization_id=$3 AND s.membership_id=$4
 AND s.identity_version=$5 AND s.account_version=$6 AND s.member_type='EMPLOYEE' AND platform_session_active(s.id)
 AND authorization_identity_deadline(b.user_id,b.global_session_id,b.oidc_grant_id) IS NOT NULL
),
ancestors AS (
 SELECT id,parent_id FROM organizations WHERE id=$3 AND tenant_id=$2
 UNION SELECT o.id,o.parent_id FROM organizations o JOIN ancestors a ON a.parent_id=o.id WHERE o.tenant_id=$2
),
orgs AS (
 SELECT id,parent_id,expires_at FROM organizations WHERE id=$3 AND tenant_id=$2 AND org_chain_active(id)
 UNION SELECT o.id,o.parent_id,o.expires_at FROM organizations o JOIN orgs p ON p.id=o.parent_id CROSS JOIN clock
 WHERE o.tenant_id=$2 AND o.status='ENABLED' AND (o.expires_at IS NULL OR o.expires_at>clock.at)
),
app AS (
 SELECT a.id,a.code,a.access_policy_version,
   (a.status='ENABLED' AND 'EMPLOYEE'=ANY(a.allowed_member_types)
    AND EXISTS(SELECT 1 FROM tenant_applications WHERE tenant_id=$2 AND application_id=a.id)
    AND NOT EXISTS (SELECT 1 FROM ancestors x WHERE NOT EXISTS(
      SELECT 1 FROM organization_applications oa WHERE oa.organization_id=x.id AND oa.application_id=a.id))) AS available
 FROM applications a WHERE a.id=$8
),
role_links AS (
 SELECT r.id,l.valid_from,l.valid_until FROM membership_roles l JOIN roles r ON r.id=l.role_id
 WHERE l.membership_id=$4 AND l.organization_id=$3 AND l.tenant_id=$2 AND r.tenant_id=$2
 AND r.organization_id IN (SELECT id FROM ancestors) AND l.status='ENABLED' AND r.status='ENABLED'
),
active_depts AS (
 SELECT d.id,d.parent_id FROM departments d WHERE organization_id=$3 AND department_chain_enabled(d.id)
),
member_depts AS (
 SELECT l.department_id,l.valid_from,l.valid_until FROM membership_departments l JOIN active_depts d ON d.id=l.department_id
 WHERE l.membership_id=$4 AND l.organization_id=$3 AND l.status='ENABLED'
),
assignments AS (
 SELECT a.id,a.position_id,a.department_id,a.valid_from,a.valid_until FROM membership_position_assignments a
 JOIN positions p ON p.id=a.position_id AND p.organization_id=$3 AND p.status='ENABLED'
 WHERE a.membership_id=$4 AND a.organization_id=$3 AND a.status='ENABLED'
 AND (a.department_id IS NULL OR a.department_id IN (SELECT id FROM active_depts))
),
active_assignments AS (
 SELECT a.* FROM assignments a CROSS JOIN clock
 WHERE a.valid_from<=clock.at AND (a.valid_until IS NULL OR a.valid_until>clock.at)
 AND (a.department_id IS NULL OR EXISTS (SELECT 1 FROM member_depts d WHERE d.department_id=a.department_id
    AND d.valid_from<=clock.at AND (d.valid_until IS NULL OR d.valid_until>clock.at)))
),
menus_for_app AS (
 SELECT m.id,m.permission,m.status,
   (EXISTS(SELECT 1 FROM tenant_menus tm WHERE tm.tenant_id=$2 AND tm.menu_id=m.id)
   AND NOT EXISTS(SELECT 1 FROM ancestors x WHERE NOT EXISTS(SELECT 1 FROM organization_menus om WHERE om.organization_id=x.id AND om.menu_id=m.id))) AS granted
 FROM menus m WHERE m.application_id=$8
),
functions AS (
 SELECT p.id,p.code,
 COALESCE((SELECT m.title FROM menus m WHERE m.application_id=p.application_id AND m.permission=p.code AND m.type IN ('MENU','BUTTON') ORDER BY (m.type='BUTTON'),m.sort_order,m.id LIMIT 1),p.code) AS label,
 COALESCE((SELECT jsonb_agg(DISTINCT r.id ORDER BY r.id) FROM role_links r JOIN role_menus rm ON rm.role_id=r.id
     JOIN menus_for_app m ON m.id=rm.menu_id CROSS JOIN clock WHERE m.permission=p.code AND m.status='ENABLED'
     AND m.granted AND r.valid_from<=clock.at AND (r.valid_until IS NULL OR r.valid_until>clock.at)), '[]') AS roles,
 (p.status='ENABLED' AND EXISTS(SELECT 1 FROM menus_for_app m WHERE m.permission=p.code AND m.status='ENABLED' AND m.granted)) AS within_ceiling,
 EXISTS(SELECT 1 FROM membership_function_exclusions f WHERE f.membership_id=$4 AND f.application_id=$8 AND f.permission_id=p.id) AS excluded,
 COALESCE((SELECT jsonb_agg(d.required_permission_id ORDER BY d.required_permission_id) FROM application_permission_dependencies d WHERE d.application_id=$8 AND d.permission_id=p.id),'[]') AS requires
 FROM application_permissions p WHERE p.application_id=$8 AND p.status='ENABLED'
),
sources AS (
 SELECT a.id AS assignment,a.position_id AS position,a.department_id AS department,p.id AS policy,p.published_version AS revision,
 jsonb_build_object('resource', r.resource, 'action',r.action,'allow',r.allow) AS rule
 FROM active_assignments a JOIN position_data_policies l ON l.position_id=a.position_id AND l.organization_id=$3
 JOIN data_policies p ON p.id=l.policy_id AND p.organization_id=$3 AND p.application_id=$8 AND p.status='ENABLED'
 JOIN data_policy_rules r ON r.policy_id=p.id AND r.version=p.published_version
),
restrictions AS (
 SELECT resource,action,disabled,retain,exclude FROM membership_data_restrictions WHERE membership_id=$4 AND application_id=$8
),
transitions AS (
 SELECT valid_from AS point FROM role_links UNION SELECT valid_until FROM role_links
 UNION SELECT valid_from FROM member_depts UNION SELECT valid_until FROM member_depts
 UNION SELECT valid_from FROM assignments UNION SELECT valid_until FROM assignments
 UNION SELECT expires_at FROM orgs
)
SELECT jsonb_build_object(
 'deadline',LEAST(i.deadline,(SELECT min(point) FROM transitions CROSS JOIN clock WHERE point>clock.at)),
 'platform_root',i.platform_root,'tenant_root',i.tenant_root,'organization_kind',i.organization_type,
 'application_available',a.available,'native',a.code='system',
 'organizations',COALESCE((SELECT jsonb_agg(jsonb_build_object('id',id,'parent',parent_id) ORDER BY id) FROM orgs),'[]'),
 'departments',COALESCE((SELECT jsonb_agg(jsonb_build_object('id',id,'parent',parent_id) ORDER BY id) FROM active_depts),'[]'),
 'member_departments',COALESCE((SELECT jsonb_agg(DISTINCT department_id ORDER BY department_id) FROM member_depts CROSS JOIN clock WHERE valid_from<=clock.at AND (valid_until IS NULL OR valid_until>clock.at)),'[]'),
 'functions',COALESCE((SELECT jsonb_agg(to_jsonb(f) ORDER BY f.id) FROM functions f),'[]'),
 'sources',COALESCE((SELECT jsonb_agg(to_jsonb(s) ORDER BY assignment,policy,rule->>'resource',rule->>'action') FROM sources s),'[]'),
 'restrictions',COALESCE((SELECT jsonb_agg(to_jsonb(r) ORDER BY resource,action) FROM restrictions r),'[]'),
 'dependency_revision',jsonb_build_array(a.access_policy_version,
    (SELECT relationship_version FROM memberships WHERE id=$4),
    (SELECT revision FROM membership_customizations WHERE membership_id=$4),
    (SELECT jsonb_agg(to_jsonb(r) ORDER BY id,valid_from) FROM role_links r),
    (SELECT jsonb_agg(to_jsonb(r) ORDER BY id) FROM assignments r),
    (SELECT jsonb_agg(to_jsonb(r) ORDER BY department_id,valid_from) FROM member_depts r)))
FROM identity i CROSS JOIN app a
