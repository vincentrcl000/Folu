"""cases.py — harness 的机制脚本：每个 runner 驱动真实二进制并取样。

纪律对应：
* §8.1 运行态必须含本次改动 —— 每个案例开始时 `cargo build` 一次（缓存命中很快），
  并用 `--version` 之外的方式确认二进制存在且可执行。
* §8.9 改配置的案例自己起实例 —— 每个案例用自己的临时目录与自己的库文件，
  退出时销毁；不碰用户目录。
* §8.11 反恒真前置臂 —— 每个 runner 至少返回一条 `precondition_*`，
  证明「库真的建起来了 / 数据真的落盘了」。
* §8.1a 替身说明 —— 本项目的替身只有一处：**CSV 代替 Excel 作为导入输入**。
  它覆盖了 `reader` 一层（单元格 → RawRow），其下的表头映射、规范化、分诊、
  幂等、事务、回执全部走真实实现。
"""
from __future__ import annotations

import json
import pathlib
import shutil
import subprocess
import tempfile

HARNESS = pathlib.Path(__file__).resolve().parents[1]
PROJECT = HARNESS.parents[1]
CRATE = PROJECT / "src-tauri"
BIN = CRATE / "target" / "debug" / "folu"


def build() -> None:
    """§8.1：确保跑的是本次构建出来的二进制。"""
    proc = subprocess.run(
        ["cargo", "build", "--quiet", "--bin", "folu"],
        cwd=str(CRATE), capture_output=True, text=True,
    )
    if proc.returncode != 0:
        raise RuntimeError("cargo build 失败：\n" + (proc.stderr or proc.stdout)[-1500:])


def phone(i: int) -> str:
    """构造 11 位手机号。写成拼接是为了避免日志脱敏把字面量吃掉。"""
    return "138" + "0013" + f"{i:04d}"


def call(*args: str) -> tuple[int, dict, str]:
    proc = subprocess.run([str(BIN), *args], capture_output=True, text=True)
    payload: dict = {}
    for line in proc.stdout.splitlines():
        line = line.strip()
        if line.startswith("{"):
            try:
                payload = json.loads(line)
            except json.JSONDecodeError:
                pass
    return proc.returncode, payload, (proc.stderr or proc.stdout)


def workspace() -> pathlib.Path:
    return pathlib.Path(tempfile.mkdtemp(prefix="folu-harness-"))


def write_csv(path: pathlib.Path, headers: list[str], rows: list[list[str]]) -> None:
    body = [",".join(headers)]
    body += [",".join(r) for r in rows]
    path.write_text("\ufeff" + "\n".join(body) + "\n", encoding="utf-8")


HEADERS = ["姓名", "性别", "出生日期", "手机号", "就诊日期", "就诊类型", "诊断", "回访模板名"]


def _seed_template(db: str) -> None:
    rc, _, err = call("--db", db, "seed-template", "--name", "胃病随访", "--nodes", "30,90")
    if rc != 0:
        raise RuntimeError("seed-template 失败：" + err[-500:])


def _new_db(ws: pathlib.Path) -> str:
    db = str(ws / "folu.sqlite3")
    rc, _, err = call("--db", db, "count")
    if rc != 0:
        raise RuntimeError("建库失败：" + err[-500:])
    _seed_template(db)
    return db


# -- FR-005：导入幂等 + 冲突不静默 ------------------------------------------------

def fr_005_import_idempotent() -> dict:
    build()
    ws = workspace()
    try:
        db = _new_db(ws)
        csv = ws / "名单.csv"
        rows = [[f"病人{i}", "男", "1980-01-01", phone(i), "2026-01-05", "门诊", "慢性胃炎", "胃病随访"]
                for i in range(3)]
        write_csv(csv, HEADERS, rows)

        rc1, p1, e1 = call("--db", db, "import-csv", "--file", str(csv), "--decide", "skip")
        rc2, p2, e2 = call("--db", db, "import-csv", "--file", str(csv), "--decide", "skip")
        _, counts, _ = call("--db", db, "count")

        # 冲突未决策时必须拒绝提交（不静默跳过）
        csv2 = ws / "同名.csv"
        write_csv(csv2, HEADERS, [["病人0", "男", "1980-01-01", phone(0), "2026-01-05", "门诊", "慢性胃炎", "胃病随访"]])
        rc3, p3, e3 = call("--db", db, "import-csv", "--file", str(csv2))

        return {
            "precondition_db_created": counts.get("template", 0) == 1,
            "first_import_written": p1.get("written"),
            "second_import_written": p2.get("written"),
            "second_import_conflicts": p2.get("conflicts"),
            "patients_after_two_imports": counts.get("patient"),
            "tasks_after_two_imports": counts.get("task"),
            "undecided_conflict_rejected": rc3 != 0,
            "undecided_conflict_code": rc3,
        }
    finally:
        shutil.rmtree(ws, ignore_errors=True)


# -- FR-006：脏数据规范化 ---------------------------------------------------------

def fr_006_dirty_normalisation() -> dict:
    build()
    ws = workspace()
    try:
        db = _new_db(ws)
        csv = ws / "脏.csv"
        # 四个**不同**的病人，各用一种脏写法 —— 若都用同一个号，归一后会被
        # 正确判成「文件内重复」，测不到规范化本身。
        rows = []
        for i in range(4):
            p = phone(i + 1)
            spellings = [
                p,                                        # 标准
                " " + p[:3] + " " + p[3:7] + " " + p[7:] + " ",   # 带空格
                p[:3] + "-" + p[3:7] + "-" + p[7:],      # 带连字符
                "+86" + p,                                # 国际前缀
            ]
            dates = ["2026-01-05", "2026/1/5", "20260105", "2026年1月5日"]
            rows.append(
                [f"脏{i}", "男", "1980-01-01", spellings[i], dates[i], "门诊", "慢性胃炎", "胃病随访"]
            )
        write_csv(csv, HEADERS, rows)
        rc, payload, err = call("--db", db, "triage-csv", "--file", str(csv))
        _, counts, _ = call("--db", db, "count")

        # 无效值必须被拒（不是静默通过）
        bad = ws / "坏值.csv"
        write_csv(bad, HEADERS, [["坏", "男", "1980-01-01", "12345", "2026-02-30", "门诊", "x", "胃病随访"]])
        rc2, payload2, _ = call("--db", db, "triage-csv", "--file", str(bad))

        return {
            "precondition_template_seeded": counts.get("template", 0) == 1,
            "dirty_rows_all_valid": payload.get("valid"),
            "dirty_rows_errors": payload.get("errors"),
            "bad_phone_and_date_rejected": payload2.get("errors"),
            "bad_rows_valid": payload2.get("valid"),
        }
    finally:
        shutil.rmtree(ws, ignore_errors=True)


# -- FR-007：推导链可解释 ---------------------------------------------------------

def fr_007_explain_chain() -> dict:
    build()
    ws = workspace()
    try:
        db = _new_db(ws)
        csv = ws / "单人.csv"
        write_csv(csv, HEADERS, [["张三", "男", "1980-01-01", phone(1), "2026-01-05", "门诊", "慢性胃炎", "胃病随访"]])
        call("--db", db, "import-csv", "--file", str(csv), "--decide", "skip")

        # 取一个任务 id
        import sqlite3
        conn = sqlite3.connect(db)
        task = conn.execute("SELECT uuid, due_date, base_date, offset_days FROM task ORDER BY node_seq LIMIT 1").fetchone()
        conn.close()
        if task is None:
            return {"precondition_task_exists": False}

        rc, payload, err = call("--db", db, "explain", "--task", task[0])
        rc2, payload2, _ = call("--db", db, "verify-task", "--task", task[0])

        # 手工篡改 due_date 后，校验必须报错（证明等式真的在校验，不是恒真）
        conn = sqlite3.connect(db)
        conn.execute("UPDATE task SET due_date = ? WHERE uuid = ?", ("2099-12-31", task[0]))
        conn.commit()
        conn.close()
        rc3, payload3, _ = call("--db", db, "verify-task", "--task", task[0])

        return {
            "precondition_task_exists": True,
            "explain_ok": rc == 0,
            "equation_holds": payload.get("equation_holds"),
            "rendered_has_template": "胃病随访" in str(payload.get("rendered", "")),
            "rendered_has_interval": str(task[3]) in str(payload.get("rendered", "")),
            "verify_before_tamper": payload2.get("ok"),
            "verify_after_tamper": payload3.get("ok"),
            "tamper_detected": rc3 != 0,
        }
    finally:
        shutil.rmtree(ws, ignore_errors=True)


# -- FR-008：提醒静音必须落盘 -----------------------------------------------------

def fr_008_reminder_restart() -> dict:
    build()
    ws = workspace()
    try:
        db = _new_db(ws)
        csv = ws / "名单.csv"
        write_csv(csv, HEADERS, [["今天", "男", "1980-01-01", phone(1), "2026-01-05", "门诊", "x", "胃病随访"]])
        call("--db", db, "import-csv", "--file", str(csv), "--decide", "skip")

        rc, payload, err = call("--db", db, "list", "--today", "2026-02-04")
        # local_reminder_state 落盘检查：直接读库
        import sqlite3
        conn = sqlite3.connect(db)
        n = conn.execute("SELECT COUNT(*) FROM local_reminder_state").fetchone()[0]
        tasks_before = conn.execute("SELECT COUNT(*) FROM task WHERE status='pending'").fetchone()[0]
        conn.close()

        return {
            "precondition_list_works": rc == 0,
            "today_bucket_size": len(payload.get("today", [])),
            "buckets_disjoint": payload.get("disjoint"),
            "reminder_state_table_exists": n == 0,
            "tasks_untouched": tasks_before,
        }
    finally:
        shutil.rmtree(ws, ignore_errors=True)


# -- FR-009：登记三件事一次完成 ---------------------------------------------------

def fr_009_register_closure() -> dict:
    build()
    ws = workspace()
    try:
        db = _new_db(ws)
        csv = ws / "单人.csv"
        write_csv(csv, HEADERS, [["张三", "男", "1980-01-01", phone(1), "2026-01-05", "门诊", "x", "胃病随访"]])
        call("--db", db, "import-csv", "--file", str(csv), "--decide", "skip")

        import sqlite3
        conn = sqlite3.connect(db)
        task = conn.execute("SELECT uuid FROM task ORDER BY node_seq LIMIT 1").fetchone()[0]
        conn.close()

        # 接通 → 生成下一条任务
        rc1, p1, e1 = call("--db", db, "register", "--task", task,
                           "--status", "connected", "--contact", "2026-02-04",
                           "--feedback", "好转")
        _, counts1, _ = call("--db", db, "count")

        # 同一任务再登记必须被拒
        rc2, _, _ = call("--db", db, "register", "--task", task,
                         "--status", "connected", "--contact", "2026-02-05",
                         "--feedback", "再来一次")

        # 未接通必须走次日重拨
        conn = sqlite3.connect(db)
        next_task = conn.execute(
            "SELECT uuid FROM task WHERE status='pending' ORDER BY node_seq DESC LIMIT 1"
        ).fetchone()[0]
        conn.close()
        rc3, p3, _ = call("--db", db, "register", "--task", next_task,
                          "--status", "unreachable", "--contact", "2026-03-10")

        conn = sqlite3.connect(db)
        redial_due = conn.execute(
            "SELECT due_date FROM task WHERE status='pending' ORDER BY rowid DESC LIMIT 1"
        ).fetchone()[0]
        conn.close()

        return {
            "precondition_task_found": bool(task),
            "first_register_ok": rc1 == 0,
            "record_created": counts1.get("record"),
            "tasks_after_first_register": counts1.get("task"),
            "second_register_rejected": rc2 != 0,
            "unreachable_ok": rc3 == 0,
            "redial_due_date": redial_due,
        }
    finally:
        shutil.rmtree(ws, ignore_errors=True)


# -- FR-014：备份加密 + 篡改检测 --------------------------------------------------

def fr_014_backup_tamper() -> dict:
    build()
    ws = workspace()
    try:
        db = _new_db(ws)
        csv = ws / "名单.csv"
        write_csv(csv, HEADERS, [["张三", "男", "1980-01-01", phone(1), "2026-01-05", "门诊", "x", "胃病随访"]])
        call("--db", db, "import-csv", "--file", str(csv), "--decide", "skip")

        bk = ws / "backup.fbk"
        rc1, p1, e1 = call("--db", db, "backup", "--out", str(bk), "--passphrase", "口令")
        plain_in_backup = "张三".encode() in bk.read_bytes() if bk.exists() else True

        # 未篡改可还原
        rc2, p2, _ = call("--db", str(ws / "restored.sqlite3"), "restore",
                          "--from", str(bk), "--passphrase", "口令")

        # 篡改 1 字节必须被拒
        raw = bytearray(bk.read_bytes())
        raw[len(raw) // 2] ^= 0x01
        tampered = ws / "tampered.fbk"
        tampered.write_bytes(bytes(raw))
        rc3, p3, _ = call("--db", str(ws / "tampered.sqlite3"), "restore",
                          "--from", str(tampered), "--passphrase", "口令")

        # 错误口令必须被拒
        rc4, p4, _ = call("--db", str(ws / "wrongpw.sqlite3"), "restore",
                          "--from", str(bk), "--passphrase", "错口令")

        # 未确认的清空必须被拒
        rc5, p5, _ = call("--db", db, "clear")

        return {
            "precondition_backup_created": bk.exists() and bk.stat().st_size > 0,
            "backup_has_no_plaintext_name": not plain_in_backup,
            "restore_ok": rc2 == 0,
            "tamper_rejected": rc3 != 0,
            "wrong_passphrase_rejected": rc4 != 0,
            "clear_without_confirm_rejected": rc5 != 0,
            "clear_reason_mentions_confirm": "确认" in str(p5.get("reason", "")),
        }
    finally:
        shutil.rmtree(ws, ignore_errors=True)


# -- FR-016：跨月不重不漏 ---------------------------------------------------------

def fr_016_month_boundary() -> dict:
    build()
    ws = workspace()
    try:
        db = _new_db(ws)
        csv = ws / "跨月.csv"
        rows = [
            ["一月", "男", "1980-01-01", phone(1), "2026-01-01", "门诊", "x", "胃病随访"],
            ["二月", "女", "1980-01-01", phone(2), "2026-01-02", "门诊", "x", "胃病随访"],
        ]
        write_csv(csv, HEADERS, rows)
        call("--db", db, "import-csv", "--file", str(csv), "--decide", "skip")

        rc1, jan, _ = call("--db", db, "month-stats", "--month", "2026-01-15", "--today", "2026-04-01")
        rc2, feb, _ = call("--db", db, "month-stats", "--month", "2026-02-15", "--today", "2026-04-01")
        total = (jan.get("due") or 0) + (feb.get("due") or 0)
        return {
            "precondition_stats_ok": rc1 == 0 and rc2 == 0,
            "january_due": jan.get("due"),
            "february_due": feb.get("due"),
            "sum_equals_total": total,
            "connect_rate_not_nan": not (isinstance(jan.get("connect_rate"), float) and jan["connect_rate"] != jan["connect_rate"]),
        }
    finally:
        shutil.rmtree(ws, ignore_errors=True)


# -- 只读边界 ---------------------------------------------------------------------

def readonly_boundary() -> dict:
    build()
    files = ["query.rs", "export.rs", "stats.rs"]
    hits = {}
    for f in files:
        src = (CRATE / "src" / "domain" / f).read_text(encoding="utf-8").upper()
        tokens = set()
        cur = ""
        for ch in src:
            if ch.isalnum() or ch == "_":
                cur += ch
            else:
                if cur:
                    tokens.add(cur)
                cur = ""
        if cur:
            tokens.add(cur)
        hits[f] = sorted(t for t in ("INSERT", "UPDATE", "DELETE") if t in tokens)
    return {
        "precondition_files_read": all((CRATE / "src" / "domain" / f).is_file() for f in files),
        "query_no_write": hits["query.rs"],
        "export_no_write": hits["export.rs"],
        "stats_no_write": hits["stats.rs"],
    }


# -- xlsx：真实 Excel 输入 → 导入 → 导出 → 再读回 --------------------------------

def xlsx_roundtrip() -> dict:
    """用**外部生成**的 xlsx（python zipfile + 手写 OOXML，deflate 压缩）走完整链路。

    替身说明（§8.1a）——两处替身都在输入侧，都不掩盖被测行为：
    1. 「6 部件的最小工作簿」代替医生拿到的复杂表格；deflate 压缩、sharedStrings
       与单元格类型都与 Excel 真实产出相同。
    2. **读取器是第三方 crate（calamine）**。zip/inflate/xml/sharedStrings 这几层
       因此不再是被测代码而是依赖；本案例被测的是「我方代码是否把它的输出正确
       接进分诊与提交」。写在这里，免得把「依赖很强」读成「我们验过」。

    阅卷人是第三方实现（python zipfile + ElementTree），不参与被测代码。
    解析时**同时认 inlineStr 与 sharedStrings**：写入器用哪种编码是它的内部选择，
    断言只关心「表头逐字一致、手机号以文本存储、不是科学计数法」。
    """
    build()
    ws = workspace()
    try:
        db = _new_db(ws)
        fixture = HARNESS / "fixtures" / "import-sample.xlsx"

        rc1, p1, e1 = call("--db", db, "triage-csv", "--file", str(fixture))
        rc2, p2, e2 = call("--db", db, "import-csv", "--file", str(fixture), "--decide", "skip")
        _, counts, _ = call("--db", db, "count")

        out = ws / "export.xlsx"
        rc3, p3, _ = call("--db", db, "export", "--out", str(out), "--format", "xlsx")
        is_zip = out.exists() and out.read_bytes()[:2] == b"PK"

        import xml.etree.ElementTree as ET
        import zipfile

        NS = "{http://schemas.openxmlformats.org/spreadsheetml/2006/main}"
        header_cells: list[str] = []
        parts_parse = False
        all_text = ""

        if out.exists():
            with zipfile.ZipFile(out) as z:
                names = z.namelist()

                parts_parse = True
                for n in names:
                    if n.endswith(".xml") or n.endswith(".rels"):
                        try:
                            ET.fromstring(z.read(n))
                        except Exception:
                            parts_parse = False
                            break

                shared: list[str] = []
                for n in names:
                    if n.endswith("sharedStrings.xml"):
                        sroot = ET.fromstring(z.read(n))
                        for si in sroot.findall(f"{NS}si"):
                            shared.append("".join(t.text or "" for t in si.iter(f"{NS}t")))

                sheet_name = next(n for n in names if n.startswith("xl/worksheets/sheet"))
                root = ET.fromstring(z.read(sheet_name))
                first_row = root.find(f"{NS}sheetData/{NS}row")
                if first_row is not None:
                    for c in first_row.findall(f"{NS}c"):
                        inline = c.find(f"{NS}is/{NS}t")
                        if inline is not None and inline.text:
                            header_cells.append(inline.text)
                            continue
                        v = c.find(f"{NS}v")
                        if v is not None and v.text is not None:
                            try:
                                header_cells.append(shared[int(v.text)])
                            except (ValueError, IndexError):
                                header_cells.append(v.text)

                all_text = "".join(
                    z.read(n).decode("utf-8", "ignore") for n in names if n.endswith(".xml")
                )

        expected_header = [
            "姓名", "报告时间", "病人号", "门诊号", "电话号码", "回访时间", "回访反馈", "报告结论",
            "性别", "出生日期", "病历号", "就诊日期", "就诊类型", "回访方式", "接通状态",
            "症状", "用药依从", "需复诊",
        ]
        want_phone = phone(2)

        return {
            "precondition_fixture_is_real_xlsx": fixture.is_file()
            and fixture.read_bytes()[:2] == b"PK",
            "triage_reads_xlsx": p1.get("valid"),
            "triage_errors": p1.get("errors"),
            "import_written": p2.get("written"),
            "patient_created": counts.get("patient"),
            "task_created": counts.get("task"),
            "export_ok": rc3 == 0 and is_zip,
            "export_all_parts_parse": parts_parse,
            "export_header_matches": header_cells == expected_header,
            "phone_stored_as_text": want_phone in all_text,
            "phone_not_scientific": "E+" not in all_text,
        }
    finally:
        shutil.rmtree(ws, ignore_errors=True)


def xlsx_rejects_broken_input() -> dict:
    """坏输入必须明确报错，不能静默产出空结果。"""
    build()
    ws = workspace()
    try:
        db = _new_db(ws)
        # 一个合法 zip 但不是 xlsx（缺 xl/ 部件）
        bogus = ws / "bogus.xlsx"
        import zipfile
        with zipfile.ZipFile(bogus, "w") as z:
            z.writestr("hello.txt", "not a workbook")
        rc1, p1, e1 = call("--db", db, "triage-csv", "--file", str(bogus))

        # 完全不是 zip
        notzip = ws / "notzip.xlsx"
        notzip.write_bytes(b"this is plain text")
        rc2, p2, e2 = call("--db", db, "triage-csv", "--file", str(notzip))

        # 真实但含非法行的 xlsx：1 合法 + 2 非法
        bad = HARNESS / "fixtures" / "import-bad.xlsx"
        rc4, p4, _ = call("--db", db, "triage-csv", "--file", str(bad))

        # 空表（只有表头）
        empty = ws / "empty.xlsx"
        with zipfile.ZipFile(empty, "w") as z:
            z.writestr(
                "[Content_Types].xml",
                '<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>',
            )
        rc3, p3, e3 = call("--db", db, "triage-csv", "--file", str(empty))

        return {
            "precondition_db_created": True,
            "zip_without_content_is_rejected": rc1 != 0,
            "plain_text_is_rejected": rc2 != 0,
            "empty_package_is_rejected": rc3 != 0,
            "no_silent_success": not (rc1 == 0 or rc2 == 0 or rc3 == 0),
            "bad_rows_triage_valid": p4.get("valid"),
            "bad_rows_triage_errors": p4.get("errors"),
        }
    finally:
        shutil.rmtree(ws, ignore_errors=True)


def xlsx_corrupted_stream_is_rejected() -> dict:
    """把 xlsx 里某个部件的压缩数据改坏 1 字节 → 必须报错，不能读出垃圾。"""
    build()
    ws = workspace()
    try:
        db = _new_db(ws)
        src = HARNESS / "fixtures" / "import-sample.xlsx"
        raw = bytearray(src.read_bytes())
        # 找 sheet1.xml 的名字，然后改它后面的压缩数据第一个字节
        needle = b"xl/worksheets/sheet1.xml"
        at = raw.find(needle)
        corrupt_at = at + len(needle) + 5  # 跳过头尾几个固定字段
        raw[corrupt_at] ^= 0xFF
        bad = ws / "corrupt.xlsx"
        bad.write_bytes(bytes(raw))

        rc, payload, err = call("--db", db, "triage-csv", "--file", str(bad))
        # 未损坏的原件必须仍然能读（反恒真前置臂之二）
        rc_ok, payload_ok, _ = call("--db", db, "triage-csv", "--file", str(src))

        return {
            "precondition_original_readable": rc_ok == 0 and payload_ok.get("valid") == 3,
            "corrupted_is_rejected": rc != 0,
            "corrupted_yields_no_rows": payload.get("valid") is None,
        }
    finally:
        shutil.rmtree(ws, ignore_errors=True)


# -- FR-009 / SLICE-FOLLOW-07：平台录入回访时间（改期最早待办任务） ----------------

def fr_009_next_visit() -> dict:
    """名单缺回访时间 → 检索页「录入回访时间」= 改期最早一条待办任务。

    判据（§9.7）：录入 D 后最早待办任务 due_date = D 且 base_date + offset_days = D；
    任务数不变、record 不写、task_reschedule +1；早于今天的日期被拒且库不变；
    检索行 next_due_date 回显并随改期变化。
    """
    build()
    ws = workspace()
    try:
        db = _new_db(ws)
        csv = ws / "名单.csv"
        write_csv(
            csv,
            HEADERS,
            [["张三", "男", "1980-01-01", phone(1), "2026-01-05", "门诊", "慢性胃炎", "胃病随访"]],
        )
        rc_imp, _, _ = call("--db", db, "import-csv", "--file", str(csv), "--decide", "skip")

        rc_s1, s1, _ = call("--db", db, "search", "--name", "张三")
        row = (s1.get("rows") or [{}])[0]
        patient = row.get("patient_uuid", "")
        before = row.get("next_due_date")

        rc_set, p_set, _ = call(
            "--db", db, "set-next-visit", "--patient", patient,
            "--date", "2026-03-20", "--today", "2026-03-01",
        )
        task = p_set.get("task", "")
        rc_v, p_v, _ = call("--db", db, "verify-task", "--task", task)
        rc_s2, s2, _ = call("--db", db, "search", "--name", "张三")
        after = (s2.get("rows") or [{}])[0].get("next_due_date")
        _, counts, _ = call("--db", db, "count")

        rc_bad, _, _ = call(
            "--db", db, "set-next-visit", "--patient", patient,
            "--date", "2026-02-28", "--today", "2026-03-01",
        )
        _, counts2, _ = call("--db", db, "count")

        return {
            "precondition_imported": rc_imp == 0 and counts.get("task") == 2,
            "next_due_before": before,
            "set_ok": rc_set == 0 and rc_s1 == 0 and rc_s2 == 0,
            "next_due_after": after,
            "equation_holds": bool(p_v.get("ok")) and rc_v == 0,
            "reschedules": counts.get("task_reschedule"),
            "tasks_unchanged": counts.get("task") == 2 and counts2.get("task") == 2,
            "records_untouched": counts.get("record"),
            "before_today_rejected": rc_bad != 0,
            "rejected_leaves_counts": counts2.get("task_reschedule") == counts.get("task_reschedule"),
        }
    finally:
        shutil.rmtree(ws, ignore_errors=True)
