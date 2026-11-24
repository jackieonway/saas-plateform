"""Check phase 6 menu and directory SQL in a disposable local PostgreSQL cluster."""
from pathlib import Path
import json
import os
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
BIN = Path('/usr/lib/postgresql/18/bin')

with tempfile.TemporaryDirectory(prefix='rust-saas-phase06-', dir='/tmp') as base:
    p = Path(base)
    assert p.resolve() == p and p.parent == Path('/tmp')
    data, socket = p / 'data', p / 'socket'
    socket.mkdir()
    env = {**os.environ, 'PGHOST': str(socket), 'PGPORT': '55496', 'PGDATABASE': 'postgres'}

    def pg(*args, sql=None):
        return subprocess.check_output(['psql', '-XqAt', '-v', 'ON_ERROR_STOP=1', *args],
                                       input=sql, text=True, encoding='utf-8', env=env)

    with (p / 'init.log').open('w') as log:
        subprocess.run([BIN / 'initdb', '-D', data, '-A', 'trust', '--no-locale', '-E', 'UTF8'], stdout=log, check=True)
    try:
        subprocess.run([BIN / 'pg_ctl', '-D', data, '-l', p / 'server.log', '-o',
                        f'-k {socket} -c listen_addresses= -p 55496', '-w', 'start'], check=True)
        pg('-f', ROOT / 'migrations/0001_init.sql')
        routes = (ROOT / 'src/data_policies/routes.rs').read_text(encoding='utf-8')
        store = (ROOT / 'src/data_policies/store.rs').read_text(encoding='utf-8')
        orgs, departments, targets = re.findall(r'query_scalar\(r#"(.*?)"#\)', routes, re.S)
        snapshot = re.search(r'query_scalar\("(SELECT jsonb_build_object\(\x27policies\x27.*?)"\)', store).group(1)
        bootstrap = (ROOT / 'initialization/0001_platform.sql').read_text(encoding='utf-8')
        sql = """BEGIN;
        CREATE TABLE public._sqlx_migrations(version bigint PRIMARY KEY, success boolean);
        INSERT INTO public._sqlx_migrations VALUES(1,true);
        SET LOCAL saas.bootstrap.username='phase06_fixture';
        SET LOCAL saas.bootstrap.password_hash='$argon2id$fixture';
        """ + bootstrap + """
        DO $$ BEGIN
          IF (SELECT count(*) FROM menus WHERE path='/system/data-policies' AND type='MENU' AND title='数据权限' AND permission='system:data-policy:read') <> 1
             OR NOT EXISTS (SELECT FROM menus m JOIN role_menus rm ON rm.menu_id=m.id JOIN organization_menus om ON om.menu_id=m.id JOIN tenant_menus tm ON tm.menu_id=m.id WHERE m.path='/system/data-policies') THEN
             RAISE EXCEPTION 'menu grants missing';
          END IF;
        END $$;
        CREATE TEMP TABLE fixture_roots AS SELECT o.id,o.tenant_id FROM organizations o JOIN tenants t ON t.id=o.tenant_id WHERE t.is_platform AND o.parent_id IS NULL;
        INSERT INTO organizations(id,tenant_id,parent_id,name,code,organization_type)
          SELECT pg_temp.platform_bootstrap_uuid_v7(),tenant_id,id,'测试分部','phase06-child','COMPANY' FROM fixture_roots;
        INSERT INTO departments(id,organization_id,name)
          SELECT pg_temp.platform_bootstrap_uuid_v7(),id,'测试部门' FROM fixture_roots;
        """ + f'PREPARE orgs(jsonb,boolean,uuid,uuid) AS {orgs}; PREPARE depts(uuid) AS {departments}; PREPARE targets(uuid) AS {targets}; PREPARE snap(uuid) AS {snapshot};' + r'''
        SELECT format('EXECUTE orgs(%L,true,%L,%L); EXECUTE orgs(%L,false,%L,%L); EXECUTE targets(%L); EXECUTE depts(%L); EXECUTE snap(%L);',
          s,r.tenant_id,r.id,s,r.tenant_id,o.id,o.id,r.id,r.id)
        FROM fixture_roots r JOIN organizations o ON o.parent_id=r.id
        CROSS JOIN LATERAL (SELECT jsonb_build_array(jsonb_build_object('tenant',r.tenant_id,'org',r.id,'subtree',true)) s) f
        \gexec
        ROLLBACK;
        '''
        rows = [json.loads(line) for line in pg(sql=sql).splitlines() if line.startswith('{')]
        assert len(rows) == 6, rows
        assert rows[1]['path'].endswith(' / 测试分部')
        assert rows[2] == rows[1], '子组织读取不得返回上级'
        assert rows[3]['path'] == rows[1]['path'], '指定组织须展示完整路径'
        assert rows[4]['path'] == '测试部门'
        assert rows[5]['policies'] == []
        print('初始化菜单授权、目录过滤、完整路径和策略快照 SQL 验证通过')
    finally:
        if (data / 'postmaster.pid').exists():
            subprocess.run([BIN / 'pg_ctl', '-D', data, '-m', 'fast', '-w', 'stop'], check=True)
assert not p.exists()
print('隔离集群及日志已清理')
