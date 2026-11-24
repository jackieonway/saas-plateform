CREATE TABLE public.data_policies (
 id uuid PRIMARY KEY CHECK(public.is_uuid_v7(id)),
 organization_id uuid NOT NULL REFERENCES public.organizations(id),
 application_id uuid NOT NULL REFERENCES public.applications(id),
 name text NOT NULL CHECK(length(name) BETWEEN 1 AND 100),
 code text NOT NULL CHECK(length(code) BETWEEN 1 AND 100),
 status text NOT NULL DEFAULT 'ENABLED' CHECK(status IN ('ENABLED','DISABLED')),
 draft_version bigint NOT NULL DEFAULT 1,
 published_version bigint,
 revision bigint NOT NULL DEFAULT 1,
 draft jsonb NOT NULL,
 UNIQUE(organization_id,application_id,code), UNIQUE(id,organization_id)
);
CREATE TABLE public.data_policy_revisions (
 policy_id uuid NOT NULL REFERENCES public.data_policies(id),
 version bigint NOT NULL CHECK(version>0),
 name text NOT NULL, code text NOT NULL,
 created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
 PRIMARY KEY(policy_id,version)
);
CREATE TABLE public.data_policy_rules (
 policy_id uuid NOT NULL, version bigint NOT NULL,
 resource text NOT NULL, action text NOT NULL, allow jsonb NOT NULL,
 PRIMARY KEY(policy_id,version,resource,action),
 FOREIGN KEY(policy_id,version) REFERENCES public.data_policy_revisions(policy_id,version)
);
ALTER TABLE public.data_policies ADD FOREIGN KEY(id,published_version) REFERENCES public.data_policy_revisions(policy_id,version) DEFERRABLE INITIALLY DEFERRED;
ALTER TABLE public.positions ADD CONSTRAINT positions_policy_org_unique UNIQUE(id,organization_id);
CREATE TABLE public.position_data_policies (
 position_id uuid NOT NULL, policy_id uuid NOT NULL, organization_id uuid NOT NULL,
 PRIMARY KEY(position_id,policy_id),
 FOREIGN KEY(position_id,organization_id) REFERENCES public.positions(id,organization_id),
 FOREIGN KEY(policy_id,organization_id) REFERENCES public.data_policies(id,organization_id)
);
CREATE INDEX position_data_policies_policy ON public.position_data_policies(policy_id,position_id);
CREATE FUNCTION public.reject_published_policy_edit() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN RAISE EXCEPTION 'published policy revision is immutable' USING ERRCODE='23514'; END $$;
CREATE TRIGGER immutable_policy_revision BEFORE UPDATE OR DELETE ON public.data_policy_revisions FOR EACH ROW EXECUTE FUNCTION public.reject_published_policy_edit();
CREATE TRIGGER immutable_policy_rule BEFORE UPDATE OR DELETE ON public.data_policy_rules FOR EACH ROW EXECUTE FUNCTION public.reject_published_policy_edit();
CREATE FUNCTION public.guard_published_rule_insert() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF EXISTS(SELECT 1 FROM public.data_policies WHERE id=NEW.policy_id AND published_version>=NEW.version) THEN
  RAISE EXCEPTION 'cannot append to a published policy' USING ERRCODE='23514';
 END IF;
 RETURN NEW;
END $$;
CREATE TRIGGER immutable_policy_rule_insert BEFORE INSERT ON public.data_policy_rules FOR EACH ROW EXECUTE FUNCTION public.guard_published_rule_insert();
CREATE TABLE public.data_policy_operations (
 id uuid PRIMARY KEY CHECK(public.is_uuid_v7(id)),
 actor_membership_id uuid NOT NULL REFERENCES public.memberships(id),
 session_id uuid NOT NULL, kind text NOT NULL, target_id uuid NOT NULL,
 digest text NOT NULL, result jsonb NOT NULL,
 created_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE TABLE public.data_policy_previews (
 token_hash text PRIMARY KEY, operation_id uuid NOT NULL,
 actor_membership_id uuid NOT NULL REFERENCES public.memberships(id),
 session_id uuid NOT NULL, kind text NOT NULL, target_id uuid NOT NULL,
 digest text NOT NULL, version text NOT NULL, expires_at timestamptz NOT NULL
);
CREATE INDEX data_policy_previews_expiry ON public.data_policy_previews(expires_at);


CREATE TABLE IF NOT EXISTS public.data_query_endpoints (
 application_id uuid NOT NULL REFERENCES public.applications(id) ON DELETE CASCADE,
 menu_id uuid NOT NULL REFERENCES public.menus(id) ON DELETE CASCADE,
 name text NOT NULL CHECK(length(name) BETWEEN 1 AND 100),
 method text NOT NULL CHECK(method IN ('GET','POST')),
 path text NOT NULL CHECK(path LIKE '/%' AND path NOT LIKE '//%'),
 resource text NOT NULL, action text NOT NULL,
 status text NOT NULL DEFAULT 'ENABLED' CHECK(status IN ('ENABLED','DISABLED')),
 created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
 updated_at timestamptz NOT NULL DEFAULT clock_timestamp(),
 PRIMARY KEY (application_id, resource, action)
);
CREATE INDEX IF NOT EXISTS data_query_endpoints_menu ON public.data_query_endpoints(menu_id);
