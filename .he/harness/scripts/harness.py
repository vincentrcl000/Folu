"""harness.py — 项目验证台的唯一运行入口。

    python3 .he/harness/scripts/harness.py run <case-id | all>
    python3 .he/harness/scripts/harness.py list

一次运行 = 一个案例一次判定。结论写进 `runs/`（不入库）与 `CASE_STATUS.md`（入库）。
案例格式见 `cases/*.yaml`：id / title / runner / assert / pass_score / isolation。

本文件不做业务断言 —— 断言在 `scripts/cases.py` 的 runner 里，本文件只负责
「跑、比对、记录」。
"""
from __future__ import annotations

import json
import pathlib
import sys
import time
import traceback

HARNESS = pathlib.Path(__file__).resolve().parents[1]
CASES = HARNESS / "cases"
RUNS = HARNESS / "runs"
STATUS = HARNESS / "CASE_STATUS.md"

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import cases as case_impl  # noqa: E402


# -- 最小 YAML 子集解析 ----------------------------------------------------------
# 只支持本目录用到的形状：顶层 `key: value`，以及一个缩进的 `assert:` 映射。
# 引入 pyyaml 需要网络；这份子集足够，且解析失败会明确报错而不是静默。

def _scalar(s: str):
    s = s.strip()
    if s in ("[]", "[ ]"):
        return []
    if s in ("{}", "{ }"):
        return {}
    if s.startswith(('"', "'")) and s.endswith(('"', "'")) and len(s) >= 2:
        return s[1:-1]
    low = s.lower()
    if low in ("true", "yes"):
        return True
    if low in ("false", "no"):
        return False
    if low in ("null", "none", "~"):
        return None
    try:
        return int(s)
    except ValueError:
        pass
    try:
        return float(s)
    except ValueError:
        pass
    return s


def parse_case(path: pathlib.Path) -> dict:
    meta: dict = {}
    asserts: dict = {}
    in_assert = False
    for lineno, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        if not raw.strip() or raw.lstrip().startswith("#"):
            continue
        indented = raw[:1] in (" ", "\t")
        if not indented:
            in_assert = False
            key, sep, val = raw.partition(":")
            if not sep:
                raise ValueError(f"{path.name}:{lineno} 不是 `key: value`：{raw!r}")
            key = key.strip()
            if key == "assert":
                in_assert = True
                continue
            meta[key] = _scalar(val)
        else:
            if not in_assert:
                raise ValueError(f"{path.name}:{lineno} 缩进行不在 assert 下：{raw!r}")
            key, sep, val = raw.strip().partition(":")
            if not sep:
                raise ValueError(f"{path.name}:{lineno} 断言不是 `name: value`：{raw!r}")
            asserts[key.strip()] = _scalar(val)
    meta["assert"] = asserts
    for required in ("id", "title", "runner", "pass_score"):
        if required not in meta:
            raise ValueError(f"{path.name} 缺字段 `{required}`")
    if not asserts:
        raise ValueError(f"{path.name} 没有任何断言 —— 没有判据的案例不算案例")
    return meta


def load_cases() -> list[dict]:
    out = []
    for p in sorted(CASES.glob("*.yaml")):
        out.append(parse_case(p))
    return out


# -- 运行 ----------------------------------------------------------------------

def run_case(case: dict) -> dict:
    runner = getattr(case_impl, str(case["runner"]), None)
    if runner is None:
        return {
            "id": case["id"],
            "ok": False,
            "score": 0,
            "error": f"runner `{case['runner']}` 不存在 —— 案例没跑",
            "checks": [],
        }
    try:
        actual = runner()
    except Exception:
        return {
            "id": case["id"],
            "ok": False,
            "score": 0,
            "error": traceback.format_exc(limit=4),
            "checks": [],
        }

    checks = []
    passed = 0
    for name, want in case["assert"].items():
        got = actual.get(name, "<缺失>")
        ok = got == want
        passed += 1 if ok else 0
        checks.append({"name": name, "want": want, "got": got, "ok": ok})

    total = len(checks)
    score = round(100.0 * passed / total, 1) if total else 0.0
    ok = score >= float(case["pass_score"]) and passed == total
    return {"id": case["id"], "ok": ok, "score": score, "checks": checks, "error": None}


def write_run(result: dict, case: dict) -> pathlib.Path:
    RUNS.mkdir(parents=True, exist_ok=True)
    stamp = time.strftime("%Y%m%dT%H%M%S")
    path = RUNS / f"{result['id']}-{stamp}.json"
    path.write_text(
        json.dumps(
            {"case": case, "result": result, "at": time.strftime("%Y-%m-%dT%H:%M:%S")},
            ensure_ascii=False,
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )
    return path


def refresh_status(results: list[dict], existing: dict) -> None:
    lines = [
        "# CASE_STATUS — 每个案例最近一次结论",
        "",
        "> 派生列（结论 / 时间 / run）由 `harness.py` 写；人类列（备注）由人写，工具不覆盖。",
        "",
        "| 案例 | 结论 | 得分 | 时间 | run | 备注 |",
        "|:--|:--|:--|:--|:--|:--|",
    ]
    for r in results:
        note = existing.get(r["id"], "")
        verdict = "PASS" if r["ok"] else "FAIL"
        lines.append(
            f"| `{r['id']}` | **{verdict}** | {r['score']} | {r.get('at','')} | "
            f"`{pathlib.Path(r.get('run','')).name}` | {note} |"
        )
    STATUS.write_text("\n".join(lines) + "\n", encoding="utf-8")


def read_existing_notes() -> dict:
    if not STATUS.is_file():
        return {}
    notes = {}
    for line in STATUS.read_text(encoding="utf-8").splitlines():
        if not line.startswith("| `"):
            continue
        parts = [p.strip() for p in line.strip("|").split("|")]
        if len(parts) >= 6:
            cid = parts[0].strip("`")
            note = parts[5]
            if note and note != "备注":
                notes[cid] = note
    return notes


def main(argv: list[str]) -> int:
    if len(argv) < 2 or argv[1] in ("-h", "--help"):
        print(__doc__)
        return 2

    cmd = argv[1]
    all_cases = load_cases()

    if cmd == "list":
        for c in all_cases:
            print(f"{c['id']:<28} {c['runner']:<28} {c['title']}")
        return 0

    if cmd != "run":
        print(f"未知命令 `{cmd}`", file=sys.stderr)
        return 2

    sel = argv[2] if len(argv) > 2 else "all"
    targets = all_cases if sel == "all" else [c for c in all_cases if c["id"] == sel]
    if not targets:
        print(f"没有匹配的案例：`{sel}`", file=sys.stderr)
        return 2

    results = []
    failed = 0
    for case in targets:
        res = run_case(case)
        path = write_run(res, case)
        res["at"] = time.strftime("%Y-%m-%dT%H:%M:%S")
        res["run"] = str(path)
        results.append(res)

        mark = "PASS" if res["ok"] else "FAIL"
        print(f"[{mark}] {res['id']}  score={res['score']}")
        for chk in res["checks"]:
            if not chk["ok"]:
                print(f"    - {chk['name']}: 期望 {chk['want']!r}，实际 {chk['got']!r}")
        if res["error"]:
            print(f"    ! {res['error'].strip().splitlines()[-1]}")
        if not res["ok"]:
            failed += 1

    refresh_status(results, read_existing_notes())
    print(f"\n{len(results) - failed}/{len(results)} 通过；台账已刷新 → {STATUS.name}")
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
