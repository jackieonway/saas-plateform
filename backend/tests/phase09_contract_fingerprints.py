"""只读复核固定 wire、平台 DTO 和 SDK 类型；不生成或覆盖任何发布物。"""
from pathlib import Path
import hashlib
import json
import unittest


BACKEND = Path(__file__).resolve().parents[1]
FIXED = BACKEND / 'tests/fixtures/micro-app-protocol'
SDK = BACKEND.parents[1] / 'saas-micro-app-sdk'


class Phase09Contracts(unittest.TestCase):
    def test_archived_fixture_checksums_are_unchanged(self):
        source = json.loads((FIXED / 'SOURCE.json').read_text(encoding='utf-8'))
        for name, expected in source['files'].items():
            with self.subTest(file=name):
                self.assertEqual(hashlib.sha256((FIXED / name).read_bytes()).hexdigest(), expected)

    def test_current_sdk_and_fixed_wire_are_identical(self):
        source = json.loads((FIXED / 'SOURCE.json').read_text(encoding='utf-8'))
        for name in ('protocol.rs', 'schema.json', 'public-wire.json', 'release.json'):
            with self.subTest(file=name):
                self.assertEqual((FIXED / name).read_bytes(), (SDK / source['sourcePaths'][name]).read_bytes())
        self.assertEqual((BACKEND / 'src/public_contract.rs').read_bytes(), (FIXED / 'protocol.rs').read_bytes())

    def test_type_and_schema_manifest_entries_match(self):
        def entries(path):
            return {entry['path']: entry for entry in json.loads(path.read_text(encoding='utf-8'))['files']}

        old = entries(FIXED / 'artifact-manifest.json')
        current = entries(SDK / 'releases/3.0.0/artifact-manifest.json')
        # 历史 JS 实现与当前 JS 实现的快照可不同；不覆盖历史归档。
        # 本阶段没有 wire 变更，规范源、类型与 Schema 必须逐字节一致。
        for name in ('protocol.rs', 'schema.json', 'types.d.ts', 'protocol.d.mts', 'index.d.mts', 'index.d.ts'):
            with self.subTest(file=name):
                self.assertEqual(old[name], current[name])
                data = (SDK / 'releases/3.0.0' / name).read_bytes()
                self.assertEqual(len(data), current[name]['bytes'])
                self.assertEqual(hashlib.sha256(data).hexdigest(), current[name]['sha256'])


if __name__ == '__main__':
    unittest.main()
