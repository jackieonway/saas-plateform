"""只在显式任务专属Unix socket集群验证实际bootstrap发布二进制，退出删除本项新库。"""
from pathlib import Path
import argparse, hashlib, json, os, secrets, subprocess, uuid
from urllib.parse import quote

parser=argparse.ArgumentParser()
parser.add_argument('--bootstrap',required=True)
args=parser.parse_args()
root=Path(os.environ['PHASE12_OWNED_PG']).resolve()
assert root.parent==Path('/tmp') and root.name.startswith('rust-saas-phase03-phase12.')
socket=str(root/'socket')
def sql(database,query):
 return subprocess.check_output(['psql','-X','-q','-h',socket,'-d',database,'-v','ON_ERROR_STOP=1','-Atc',query],text=True).strip()
cluster=sql('postgres','SELECT system_identifier FROM pg_control_system()')
assert cluster==os.environ['PERMISSIONS_PHASE03_TEST_CLUSTER_ID']
assert Path(sql('postgres',"SELECT current_setting('data_directory')")).resolve()==root/'data'
name='permissions_phase12_cli_'+uuid.uuid4().hex
assert len(name)<64
sql('postgres',f'CREATE DATABASE "{name}"')
try:
 env=os.environ.copy();user=sql('postgres','SELECT current_user');env['DATABASE_URL']=f'postgresql://{quote(user,safe="")}@localhost/{name}?host={quote(socket,safe="")}&sslmode=disable'
 env['BOOTSTRAP_ADMIN_USERNAME']='phase12-cli-admin'
 env['BOOTSTRAP_ADMIN_PASSWORD']='Fixture-A9!'+secrets.token_urlsafe(24)
 binary=str(Path(args.bootstrap).resolve())
 for _ in range(2):
  run=subprocess.run([binary],env=env,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
  if run.returncode:raise RuntimeError('bootstrap CLI failed: '+run.stderr)
  if _==0:original=sql(name,'SELECT password_hash FROM users')
  else:assert original==sql(name,'SELECT password_hash FROM users')
 schema=Path('migrations/0001_init.sql').read_bytes()
 checksum=sql(name,"SELECT encode(checksum,'hex') FROM _sqlx_migrations WHERE version=1 AND success")
 assert checksum==hashlib.sha384(schema).hexdigest()
 counts=json.loads(sql(name,"SELECT json_build_object('migrations',(SELECT count(*) FROM _sqlx_migrations),'platformTenants',(SELECT count(*) FROM tenants WHERE is_platform),'roots',(SELECT count(*) FROM organizations WHERE parent_id IS NULL),'users',(SELECT count(*) FROM users),'members',(SELECT count(*) FROM memberships),'regions',(SELECT count(*) FROM regions),'oidcClients',(SELECT count(*) FROM auth_clients),'sessions',(SELECT count(*) FROM platform_sessions))"))
 assert counts==dict(migrations=1,platformTenants=1,roots=1,users=1,members=1,regions=665923,oidcClients=0,sessions=0)
 print(json.dumps(dict(status='PASS',binaryProfile='release',bootstrapRuns=2,passwordPreserved=True,sqlxSha384=checksum,counts=counts),ensure_ascii=False,indent=2))
finally:
 sql('postgres',f'DROP DATABASE "{name}" WITH(FORCE)')
