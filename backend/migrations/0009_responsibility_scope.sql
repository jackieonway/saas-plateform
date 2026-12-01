-- 负责范围：客户成员到当前有效负责员工的受控关联。
-- 平台不推断创建人、处理人或通用 owner；该关系由受控管理接口写入。
CREATE TABLE public.customer_member_responsibilities (
    customer_membership_id uuid PRIMARY KEY,
    responsible_membership_id uuid NOT NULL,
    tenant_id uuid NOT NULL,
    organization_id uuid NOT NULL,
    version bigint NOT NULL DEFAULT 1 CHECK (version > 0),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    updated_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK (customer_membership_id <> responsible_membership_id),
    FOREIGN KEY (customer_membership_id) REFERENCES public.memberships(id) ON DELETE CASCADE,
    FOREIGN KEY (responsible_membership_id) REFERENCES public.memberships(id) ON DELETE RESTRICT,
    FOREIGN KEY (tenant_id) REFERENCES public.tenants(id),
    FOREIGN KEY (organization_id) REFERENCES public.organizations(id)
);
COMMENT ON TABLE public.customer_member_responsibilities IS '客户成员当前有效负责人；负责范围只按此受控关系求值';

CREATE TABLE public.customer_member_responsibility_history (
    id uuid PRIMARY KEY,
    customer_membership_id uuid NOT NULL,
    responsible_membership_id uuid NOT NULL,
    version bigint NOT NULL CHECK (version > 0),
    changed_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    actor_membership_id uuid NOT NULL,
    reason text NOT NULL CHECK (char_length(reason) BETWEEN 1 AND 500),
    FOREIGN KEY (customer_membership_id) REFERENCES public.memberships(id) ON DELETE CASCADE,
    FOREIGN KEY (responsible_membership_id) REFERENCES public.memberships(id),
    FOREIGN KEY (actor_membership_id) REFERENCES public.memberships(id)
);
CREATE INDEX customer_member_responsibility_history_lookup
    ON public.customer_member_responsibility_history (customer_membership_id, version DESC);

CREATE FUNCTION public.customer_member_responsibility_guard() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    c_type text;
    c_status text;
    c_org uuid;
    c_tenant uuid;
    r_type text;
    r_status text;
    r_org uuid;
    r_tenant uuid;
BEGIN
    SELECT m.member_type, m.status, m.organization_id, o.tenant_id
      INTO c_type, c_status, c_org, c_tenant
      FROM public.memberships m JOIN public.organizations o ON o.id=m.organization_id
     WHERE m.id=NEW.customer_membership_id;
    SELECT m.member_type, m.status, m.organization_id, o.tenant_id
      INTO r_type, r_status, r_org, r_tenant
      FROM public.memberships m JOIN public.organizations o ON o.id=m.organization_id
     WHERE m.id=NEW.responsible_membership_id;
    IF c_type IS NULL OR r_type IS NULL THEN
        RAISE EXCEPTION 'RESPONSIBILITY_MEMBERSHIP_MISSING';
    END IF;
    IF c_type <> 'CUSTOMER' OR c_status <> 'ENABLED' THEN
        RAISE EXCEPTION 'RESPONSIBILITY_CUSTOMER_INVALID';
    END IF;
    IF r_type <> 'EMPLOYEE' OR r_status <> 'ENABLED' THEN
        RAISE EXCEPTION 'RESPONSIBILITY_EMPLOYEE_INVALID';
    END IF;
    IF c_tenant IS DISTINCT FROM NEW.tenant_id OR r_tenant IS DISTINCT FROM NEW.tenant_id
       OR c_org IS DISTINCT FROM NEW.organization_id THEN
        RAISE EXCEPTION 'RESPONSIBILITY_TENANT_OR_ORGANIZATION_INVALID';
    END IF;
    IF NOT EXISTS (
        WITH RECURSIVE chain(id,parent_id) AS (
            SELECT id,parent_id FROM public.organizations WHERE id=c_org
            UNION ALL
            SELECT o.id,o.parent_id FROM public.organizations o JOIN chain ch ON o.id=ch.parent_id
        )
        SELECT 1 FROM chain WHERE id=r_org
    ) THEN
        RAISE EXCEPTION 'RESPONSIBILITY_EMPLOYEE_OUTSIDE_SCOPE';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER customer_member_responsibility_guard
    BEFORE INSERT OR UPDATE ON public.customer_member_responsibilities
    FOR EACH ROW EXECUTE FUNCTION public.customer_member_responsibility_guard();

DO $grant_responsibility_runtime$
DECLARE runtime_role name; owner_role name;
BEGIN
    SELECT platform_runtime, platform_owner INTO runtime_role, owner_role FROM public.identity_deployment_state WHERE singleton;
    IF FOUND THEN
        IF NOT EXISTS (SELECT 1 FROM pg_catalog.pg_roles WHERE rolname=runtime_role
            AND NOT rolsuper AND NOT rolcreatedb AND NOT rolcreaterole AND NOT rolbypassrls)
          OR NOT EXISTS (SELECT 1 FROM pg_catalog.pg_roles WHERE rolname=owner_role
            AND NOT rolcanlogin AND NOT rolsuper AND NOT rolcreatedb AND NOT rolcreaterole AND NOT rolbypassrls) THEN
            RAISE EXCEPTION 'RESPONSIBILITY_ROLE_INVALID';
        END IF;
        EXECUTE pg_catalog.format('ALTER TABLE public.customer_member_responsibilities OWNER TO %I',owner_role);
        EXECUTE pg_catalog.format('GRANT SELECT,INSERT,UPDATE,DELETE ON public.customer_member_responsibilities TO %I',runtime_role);
        EXECUTE pg_catalog.format('ALTER TABLE public.customer_member_responsibility_history OWNER TO %I',owner_role);
        EXECUTE pg_catalog.format('GRANT SELECT,INSERT ON public.customer_member_responsibility_history TO %I',runtime_role);
        EXECUTE pg_catalog.format('ALTER FUNCTION public.customer_member_responsibility_guard() OWNER TO %I',owner_role);
        EXECUTE pg_catalog.format('GRANT EXECUTE ON FUNCTION public.customer_member_responsibility_guard() TO %I',runtime_role);
    END IF;
END
$grant_responsibility_runtime$;
