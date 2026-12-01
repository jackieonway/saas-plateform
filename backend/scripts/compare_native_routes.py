#!/usr/bin/env python3
"""比较 Axum 静态路由候选和源码声明；结果须人工确认是否挂载及业务语义。"""
import argparse
from collections import Counter
import json
import re
from pathlib import Path


def canonical(path):
    if not isinstance(path, str) or not path.startswith("/"):
        raise ValueError("路由路径无效")
    return re.sub(r"\{(\*?)[^{}]+\}", lambda match: "{*}" if match.group(1) else "{}", path)


def compare(routes, declarations):
    if routes.get("schemaVersion") != 1 or declarations.get("schemaVersion") != 1:
        raise ValueError("输入版本不支持")
    declared = {(row["method"], canonical(row["route"])) for row in declarations["operations"]}
    candidates = {}
    for route in routes["candidates"]:
        path = route["path"]
        if not path.startswith("/api/"):
            continue
        for method in route["methods"]:
            key = (method, canonical(path))
            if key not in declared:
                item = candidates.setdefault(key, {"method": method, "canonicalRoute": key[1], "locations": []})
                item["locations"].append({"file": route["file"], "route": path})
    return {"sourceCandidateCount": len(routes["candidates"]),
            "unresolved": routes["unresolved"], "fileDigests": routes.get("fileDigests", {}),
            "notInDeclarations": [candidates[key] for key in sorted(candidates)],
            "limitations": "静态候选包含未挂载或条件编译代码；宏、动态路径、路由嵌套和间接方法需人工核对，POST 查询不能从方法推断"}


def reviewed(result, review):
    """仅豁免精确条目且记录理由与源码位置；失效或重复豁免必须复核。"""
    if review.get("schemaVersion") != 1:
        raise ValueError("人工复核文件版本不支持")
    def collect(rows, fields):
        out = {}
        for row in rows:
            key = tuple(row.get(field) for field in fields)
            if not all(isinstance(v, str) and v for v in key) or not all(
                isinstance(row.get(field), str) and row[field].strip() for field in ("reason", "evidence")
            ):
                raise ValueError("复核条目必须包含精确键、理由和证据位置")
            if key in out:
                raise ValueError("复核条目重复")
            out[key] = row
        return out
    route_reviews = collect(review.get("routes", []), ("method", "canonicalRoute"))
    unresolved_reviews = collect(review.get("unresolved", []), ("file", "reasonCode"))
    def locations(row):
        items = row.get("locations")
        if not isinstance(items, list) or not items:
            raise ValueError("路由复核条目必须明确列出所有源码位置")
        keys = []
        for item in items:
            if not isinstance(item, dict) or not all(isinstance(item.get(k), str) and item[k] for k in ("file", "route")):
                raise ValueError("路由源码位置无效")
            keys.append((item["file"], item["route"]))
        if len(set(keys)) != len(keys):
            raise ValueError("路由源码位置重复")
        return set(keys)
    def checked_sources(row):
        hashes = row.get("sourceHashes")
        if not isinstance(hashes, dict) or not hashes:
            raise ValueError("复核条目必须绑定源码文件摘要")
        for file, digest in hashes.items():
            if not isinstance(file, str) or not file or not isinstance(digest, str) or not re.fullmatch(r"[0-9a-f]{64}", digest):
                raise ValueError("复核源码摘要无效")
        return all(result["fileDigests"].get(file) == digest for file, digest in hashes.items())
    for row in route_reviews.values():
        if not {file for file, _ in locations(row)}.issubset(row.get("sourceHashes", {})):
            raise ValueError("路由复核缺少对应源码文件摘要")
        checked_sources(row)
    for row in unresolved_reviews.values():
        if row["file"] not in row.get("sourceHashes", {}):
            raise ValueError("未解析复核缺少对应源码文件摘要")
        checked_sources(row)
    current_routes = {(r["method"], r["canonicalRoute"]) for r in result["notInDeclarations"]}
    unresolved_counts = Counter((r["file"], r["reason"]) for r in result["unresolved"])
    current_unresolved = set(unresolved_counts)
    if any(type(row.get("count")) is not int or row["count"] < 1 for row in unresolved_reviews.values()):
        raise ValueError("未解析复核条目必须记录正整数出现次数")
    result["unreviewedCandidates"] = [r for r in result["notInDeclarations"]
        if (r["method"], r["canonicalRoute"]) not in route_reviews
        or locations(r) != locations(route_reviews[(r["method"], r["canonicalRoute"])])
        or not checked_sources(route_reviews[(r["method"], r["canonicalRoute"])])]
    result["unreviewedUnresolved"] = [r for r in result["unresolved"]
        if (r["file"], r["reason"]) not in unresolved_reviews
        or unresolved_counts[(r["file"], r["reason"])] != unresolved_reviews[(r["file"], r["reason"])]["count"]
        or not checked_sources(unresolved_reviews[(r["file"], r["reason"])])]
    result["staleReview"] = {
        "routes": sorted(route_reviews.keys() - current_routes),
        "unresolved": sorted(unresolved_reviews.keys() - current_unresolved),
    }
    result["reviewEntriesVerifyEvidence"] = False
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--routes", required=True, type=Path)
    parser.add_argument("--declarations", required=True, type=Path)
    parser.add_argument("--review", type=Path, help="人工复核清单，仅接受精确条目")
    parser.add_argument("--check", action="store_true", help="存在未复核或过期条目时返回非零")
    args = parser.parse_args()
    if args.check and not args.review:
        parser.error("--check 必须指定 --review")
    try:
        result = compare(json.loads(args.routes.read_text(encoding="utf-8")), json.loads(args.declarations.read_text(encoding="utf-8")))
        if args.review:
            result = reviewed(result, json.loads(args.review.read_text(encoding="utf-8")))
    except (ValueError, KeyError, TypeError, OSError) as error:
        parser.exit(2, f"路由候选检查失败: {error}\n")
    # 文件摘要仅用于复核，报告无需输出整棵源码的摘要。
    result.pop("fileDigests", None)
    print(json.dumps(result, ensure_ascii=False, indent=2))
    if args.check and (result["unreviewedCandidates"] or result["unreviewedUnresolved"]
                       or result["staleReview"]["routes"] or result["staleReview"]["unresolved"]):
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
