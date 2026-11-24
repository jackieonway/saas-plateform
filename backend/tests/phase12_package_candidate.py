"""Package the actual platform working tree and built release artifacts, never deploy them."""
from pathlib import Path
import argparse,hashlib,json,os,shutil,subprocess,tarfile

parser=argparse.ArgumentParser()
parser.add_argument('--output',required=True)
args=parser.parse_args()
backend=Path(__file__).resolve().parents[1];repo=backend.parent
out=Path(args.output).resolve()
assert out!=repo and repo not in out.parents,'candidate must be outside source repository'
assert not out.exists(),'refuse overwriting a candidate'
assert (repo/'frontend/dist/index.html').is_file()
bins=[backend/'target/release'/n for n in ['saas-platform-backend','platform-bootstrap','platform-migrate']]
assert all(p.is_file() for p in bins)
def sha(p,kind='sha256'):
 h=hashlib.new(kind)
 with p.open('rb') as f:
  for chunk in iter(lambda:f.read(1024*1024),b''):h.update(chunk)
 return h.hexdigest()
def command(*args):return subprocess.check_output(args,cwd=repo,text=True).strip()
raw=subprocess.check_output(['git','ls-files','-z','--cached','--others','--exclude-standard'],cwd=repo).decode().split('\0')
excluded_dirs={'.git','node_modules','target','dist','build','.cache','.phase04-verify','__pycache__'}
paths=[];excluded=[]
for name in sorted(set(filter(None,raw))):
 p=repo/name
 secret_env=p.name.startswith('.env') and not p.name.endswith('.example')
 if any(part in excluded_dirs for part in Path(name).parts) or secret_env or p.suffix in {'.key','.p12','.pfx'}:
  excluded.append(name);continue
 if p.is_file():paths.append(name)
assert 'backend/src/permission_evaluation/mod.rs' in paths
assert 'frontend/src/api/member-customizations.ts' in paths
records=[dict(path=name,bytes=(repo/name).stat().st_size,sha256=sha(repo/name)) for name in paths]
out.mkdir(parents=True)
with tarfile.open(out/'source.tar.gz','w:gz') as tar:
 for name in paths:tar.add(repo/name,arcname=name,recursive=False)
# Verify the actual archive bytes against the working-tree inventory, not only its file count.
with tarfile.open(out/'source.tar.gz','r:gz') as tar:
 for record in records:
  data=tar.extractfile(record['path']).read();assert len(data)==record['bytes'] and hashlib.sha256(data).hexdigest()==record['sha256']
(out/'source-files.json').write_text(json.dumps(records,ensure_ascii=False,indent=2)+'\n')
with tarfile.open(out/'frontend-dist.tar.gz','w:gz') as tar:tar.add(repo/'frontend/dist',arcname='dist')
for p in bins:
 dest=out/'linux-x86_64'/p.name;dest.parent.mkdir(exist_ok=True);shutil.copyfile(p,dest);dest.chmod(0o755)
(out/'README.md').write_text('# 平台权限发布候选\n\n仅供核验，不代表已部署。Linux x86_64 GNU release二进制、实际工作树源码、前端dist和摘要均在本目录。\n先核对SHA256SUMS，再按source中的backend/docs/fresh-installation.md与permission-release.md完成具体环境授权、独立新库、真实SSO/RP和受限角色交接。\n不支持旧库接管，不改SQLx checksum，不降级个人条件为更大旧scope。\n')
manifest=dict(candidate='permissions-platform-20261119-phase12',status='VALIDATION_CANDIDATE_NOT_DEPLOYED',profile='release',target='x86_64-unknown-linux-gnu',head=command('git','rev-parse','HEAD'),workingTreeDirty=bool(command('git','status','--porcelain')),sourceFiles=len(records),sourceBytes=sum(r['bytes'] for r in records),sourceExclusions=excluded,rustc=command('rustc','-V'),cargo=command('cargo','-V'),baselineSha384=sha(backend/'migrations/0001_init.sql','sha384'),initializationSha256=sha(backend/'initialization/0001_platform.sql'),sdk=dict(version='3.0.0',context='1.0',microProps='2.0',wireChanged=False),support=dict(nativeResources=['system:employee-member/read','system:customer-member/read'],personal=['disabled','retain','exclude'],relationsPerMember=dict(departments=8,positions=8,roles=8),tenantCommonWhitelist=[],legacyScopes=['ORG','ORG_SUBTREE'],unknownOrNonEquivalent='REJECT'),deploymentPerformed=False,files=[])
for p in sorted(out.rglob('*')):
 if p.is_file():manifest['files'].append(dict(path=p.relative_to(out).as_posix(),bytes=p.stat().st_size,sha256=sha(p)))
(out/'manifest.json').write_text(json.dumps(manifest,ensure_ascii=False,indent=2)+'\n')
checks=[]
for p in sorted(out.rglob('*')):
 if p.is_file():checks.append(f"{sha(p)}  {p.relative_to(out).as_posix()}")
(out/'SHA256SUMS').write_text('\n'.join(checks)+'\n')
print(json.dumps(dict(status='PASS',output=str(out),sourceFiles=len(records),sourceBytes=manifest['sourceBytes'],manifestSha256=sha(out/'manifest.json'),candidateFiles=len(checks)),ensure_ascii=False,indent=2))
