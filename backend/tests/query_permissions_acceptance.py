"""在任务专用 PostgreSQL 集群验证当前全新基线、规范授权来源和接口过滤。"""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
BIN = Path('/usr/lib/postgresql/18/bin')

with tempfile.TemporaryDirectory(
    prefix='rust-saas-phase03-query-',
    dir=os.environ.get('TASK_TMPDIR', '/var/tmp'),
) as directory:
    base = Path(directory)
    data, socket = base / 'data', base / 'socket'
    socket.mkdir()
    env = {**os.environ, 'PGHOST': str(socket), 'PGPORT': '55507', 'PGDATABASE': 'postgres', 'PGUSER': 'postgres'}

    def pg(sql=None, *args):
        return subprocess.check_output(['psql', '-XqAt', '-v', 'ON_ERROR_STOP=1', *args],
                                       input=sql, text=True, env=env)

    def bootstrap(database, source):
        pg("CREATE TABLE IF NOT EXISTS _sqlx_migrations(version bigint PRIMARY KEY,success boolean); INSERT INTO _sqlx_migrations VALUES(1,true) ON CONFLICT DO NOTHING;", '-d', database)
        pg("BEGIN; SET LOCAL saas.bootstrap.username='query_fixture'; SET LOCAL saas.bootstrap.password_hash='$argon2id$fixture';\n" + source + '\nCOMMIT;', '-d', database)

    with (base / 'init.log').open('w') as log:
        subprocess.run([BIN / 'initdb', '-D', data, '-A', 'trust', '-U', 'postgres', '--no-locale', '-E', 'UTF8'], stdout=log, check=True)
    try:
        subprocess.run([BIN / 'pg_ctl', '-D', data, '-l', base / 'server.log', '-o',
                        f'-k {socket} -c listen_addresses= -p 55507', '-w', 'start'], check=True)
        source = (ROOT / 'initialization/0001_platform.sql').read_text()
        pg('CREATE DATABASE query_fresh;')
        pg(None, '-d', 'query_fresh', '-f', str(ROOT / 'migrations/0001_init.sql'))
        bootstrap('query_fresh', source)
        # Structural proof must remain catalog-only after the authorization cutover.
        material = json.loads(pg((ROOT / 'src/database/schema_material.sql').read_text(), '-d', 'query_fresh'))
        assert isinstance(material, list) and any(item.get('name') == 'platform_member_function_allowed' for item in material)
        sys.path.insert(0, str(ROOT / 'ops/identity-recovery'))
        import inventory
        raw_inventory = json.loads(pg(inventory.capture_sql('platform'), '-d', 'query_fresh'))
        inventory.project_database('platform', raw_inventory)
        count = int(pg("SELECT count(*) FROM data_policy_rules WHERE version=1;", '-d', 'query_fresh'))
        assert count == 4, count
        assert pg("SELECT count(*) FROM menus WHERE permission LIKE 'system:data-grant:%';", '-d', 'query_fresh').strip() == '0'
        missing = int(pg("""SELECT count(*) FROM menus m WHERE NOT EXISTS (
          SELECT 1 FROM role_menus rm JOIN roles r ON r.id=rm.role_id
          WHERE rm.menu_id=m.id AND r.code='super_admin' AND r.built_in);""", '-d', 'query_fresh'))
        assert missing == 0, '初始化超管遗漏菜单权限'
        assert pg("""SELECT count(*) FROM memberships m
          JOIN users u ON u.id=m.user_id AND u.username='query_fixture' AND u.is_super_admin
          JOIN membership_roles mr ON mr.membership_id=m.id
          JOIN membership_position_assignments pa ON pa.membership_id=m.id
          JOIN position_data_policies pp ON pp.position_id=pa.position_id
          JOIN data_policies p ON p.id=pp.policy_id AND p.published_version=1;""", '-d', 'query_fresh').strip() == '1'
        bootstrap('query_fresh', source)
        assert pg("SELECT count(*) FROM users;", '-d', 'query_fresh').strip() == '1'
        assert pg("SELECT to_regclass('public.user_roles') IS NULL AND to_regclass('public.membership_data_grants') IS NULL;", '-d', 'query_fresh').strip() == 't'
        assert pg("SELECT count(*)=0 FROM information_schema.columns WHERE table_schema='public' AND table_name='memberships' AND column_name IN ('department_id','position');", '-d', 'query_fresh').strip() == 't'
        print('全新基线、超管完整菜单/角色/岗位、4项初始规则、重复初始化及旧权限表/成员旧关系列不存在：通过')
        if len(sys.argv) > 1:
            cluster = pg('SELECT system_identifier FROM pg_control_system();').strip()
            test_env = {**env, 'PERMISSIONS_PHASE03_TEST_DATABASE_URL': f'postgresql://postgres@localhost/postgres?host={socket}&port=55507',
                        'PERMISSIONS_PHASE03_TEST_CLUSTER_ID': cluster}
            cases = [
                ['routes::permission_source_tests::canonical_sources_', '--ignored'],
                ['permission_evaluation::tests::postgres_authoritative_snapshot', '--exact', '--ignored'],
                ['permission_evaluation::tests::'],
                ['data_policies::model::tests::'],
                ['membership_relation_management::tests::phase09_legacy_routes_remain_retired_when_management_disabled', '--exact', '--ignored'],
                ['app_authorization::tests::phase09_resource_adapter_projects_canonical_sources_and_capabilities', '--exact', '--ignored'],
                ['app_authorization::tests::unsupported_projection_and_customer_never_enter_employee_context', '--exact'],
                ['permission_evaluation::tests::phase09_native_list_count_and_independent_details', '--exact', '--ignored'],
            ]
            for case in cases:
                listing = subprocess.check_output([sys.argv[1], case[0], '--list'], text=True, env=test_env)
                assert any(line.endswith(': test') for line in listing.splitlines()), f'未匹配到回归用例：{case[0]}'
                subprocess.run([sys.argv[1], *case, '--test-threads=1'], env=test_env, check=True)
            assert pg("SELECT count(*) FROM pg_database WHERE datname LIKE 'permissions_phase03_%';").strip() == '0'
    finally:
        if (data / 'postmaster.pid').exists():
            subprocess.run([BIN / 'pg_ctl', '-D', data, '-m', 'fast', '-w', 'stop'], check=True)
assert not base.exists()
print('任务专用 PostgreSQL 集群、数据库和临时日志已清理；未使用容器')
