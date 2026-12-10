"""§8.4a 负向对照：把被测行为改坏 → 目标断言必须翻红 → 还原 → 必须复绿。

对每个案例只改一处、只期望它自己的断言红。任何「改坏了还是绿」的断言都是恒真的，
不该留在案例里。
"""
import pathlib
import shutil
import subprocess
import sys

PROJ = pathlib.Path("/Users/vincent/Myprojects/Folu")
HARNESS = PROJ / ".he" / "harness" / "scripts" / "harness.py"

CONTROLS = [
    {
        "case": "FR-005-import-idempotent",
        "file": "src-tauri/src/domain/import/commit.rs",
        "old": "    if !resolved.pending.is_empty() {\n        return Err(CommitError::PendingConflicts(resolved.pending.clone()));\n    }",
        "new": "    // NEGATIVE CONTROL: 去掉未决策拦截\n    if false {\n        return Err(CommitError::PendingConflicts(resolved.pending.clone()));\n    }",
        "expect": "undecided_conflict_rejected",
    },
    {
        "case": "FR-007-explain-chain",
        "file": "src-tauri/src/domain/schedule.rs",
        "old": "    let expected = due_date(t.base_date, t.offset_days);\n    if expected == t.due_date {",
        "new": "    let expected = due_date(t.base_date, t.offset_days);\n    // NEGATIVE CONTROL: 恒真\n    if true {",
        "expect": "tamper_detected",
    },
    {
        # 篡改检测是**双层**的：HMAC 认证 + 解密后校验和。只拆一层仍能检出 ——
        # 这是更强的性质。要证明断言非恒真，必须两层同时拆掉。
        "case": "FR-014-backup-tamper",
        "file": "src-tauri/src/store/backup.rs",
        "edits": [
            (
                "    if hmac_sha256(&key, body) != tag {\n        return Err(BackupError::Tampered);\n    }",
                "    // NEGATIVE CONTROL: 关掉 HMAC 认证\n    if false {\n        return Err(BackupError::Tampered);\n    }",
            ),
            (
                "    if hex(&sha256(&plain)) != meta.checksum {\n        return Err(BackupError::Tampered);\n    }",
                "    // NEGATIVE CONTROL: 关掉校验和\n    if false {\n        return Err(BackupError::Tampered);\n    }",
            ),
        ],
        "expect": "tamper_rejected",
    },
    {
        "case": "FR-016-month-boundary",
        "file": "src-tauri/src/date.rs",
        "old": "    pub fn last_of_month(self) -> Date {\n        let (y, m, _) = self.ymd();\n        Date { days: days_from_civil(y, m, days_in_month(y, m)) }\n    }",
        "new": "    pub fn last_of_month(self) -> Date {\n        // NEGATIVE CONTROL: 用 +30 天代替日历月末\n        self.add_days(30)\n    }",
        "expect": "january_due",
    },
]


def run_case(case_id: str) -> tuple[int, str]:
    p = subprocess.run(
        [sys.executable, str(HARNESS), "run", case_id],
        capture_output=True, text=True, cwd=str(PROJ),
    )
    return p.returncode, p.stdout + p.stderr


def build() -> None:
    p = subprocess.run(
        ["cargo", "build", "--quiet", "--bin", "folu"],
        cwd=str(PROJ / "src-tauri"), capture_output=True, text=True,
    )
    if p.returncode != 0:
        raise RuntimeError("build failed:\n" + (p.stderr or p.stdout)[-1200:])


failures = []
for c in CONTROLS:
    path = PROJ / c["file"]
    original = path.read_text(encoding="utf-8")
    edits = c.get("edits") or [(c["old"], c["new"])]
    patched = original
    miss = None
    for old_s, new_s in edits:
        if old_s not in patched:
            miss = old_s[:60]
            break
        patched = patched.replace(old_s, new_s, 1)
    if miss:
        failures.append(f"{c['case']}: 锚点未命中（{c['file']}）")
        print(f"[SKIP] {c['case']}: 锚点未命中 {miss!r}")
        continue
    try:
        path.write_text(patched, encoding="utf-8")
        build()

        rc_red, out_red = run_case(c["case"])
        red_ok = rc_red != 0 and c["expect"] in out_red
        print(f"[{'RED ' if red_ok else 'MISS'}] {c['case']}: 改坏后期望 `{c['expect']}` 翻红")
        if not red_ok:
            failures.append(f"{c['case']}: 改坏后未翻红（断言恒真）")
            print("   ", [l for l in out_red.splitlines() if "PASS" in l or "FAIL" in l][:3])
    finally:
        path.write_text(original, encoding="utf-8")
        build()

    rc_green, out_green = run_case(c["case"])
    green_ok = rc_green == 0
    print(f"[{'GREEN' if green_ok else 'STILL-RED'}] {c['case']}: 还原后复绿")
    if not green_ok:
        failures.append(f"{c['case']}: 还原后仍红")
        print("   ", [l for l in out_green.splitlines() if "FAIL" in l][:3])

print()
if failures:
    print("负向对照未通过：")
    for f in failures:
        print(" -", f)
    sys.exit(1)
print(f"负向对照全部通过（{len(CONTROLS)} 个案例各自改坏→翻红→还原→复绿）")
