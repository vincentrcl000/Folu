//! `folu` 命令行出口 —— 命令层的最小实现，也是 harness 的驱动入口。
//!
//! 每个子命令 = 一次用例调用，输出 JSON（一行一个键值对象）或直接给出结论。
//! 它只做「参数翻译 + 结果序列化」，业务判断全在 `folu_core` 里。

use folu_core::date::Date;
use folu_core::domain::export::{export_pending_as, export_records, ExportRequest, Format};
use folu_core::domain::followup::list;
use folu_core::domain::import::commit::{
    commit, resolve, to_csv, Confirmations, ConflictDecision, NoTasks,
};
use folu_core::domain::import::validate::{map_headers, triage_with_template, Lookup, RawRow};
use folu_core::domain::import::normalize::{norm_date, norm_gender, norm_opt_date, norm_opt_phone, norm_text};
use folu_core::domain::query::Filter;
use folu_core::domain::schedule::{explain, generate, verify, GenerateRequest, RescheduleRow, TaskFacts};
use folu_core::domain::stats::{distribution, month_stats};
use folu_core::store::backup::{clear_all_data, create_backup, data_dir, restore_backup};
use folu_core::store::migrate::{all_counts, migrate};
use folu_core::store::patient::{Gender, MergePolicy, NewPatient, PatientRepo};
use folu_core::store::sqlite::{Db, Value};
use folu_core::store::task::{NewTask, TaskRepo, TaskStatus};
use folu_core::store::template::{TaskKind, TemplateRepo};
use folu_core::store::visit::{NewVisit, VisitRepo};
use folu_core::uuid::Uuid;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("folu: {e}");
            ExitCode::FAILURE
        }
    }
}

fn opt<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(|s| s.as_str())
}

fn db_path(args: &[String]) -> Result<String, String> {
    opt(args, "--db")
        .map(|s| s.to_string())
        .ok_or_else(|| "缺少 --db <path>".to_string())
}

fn open(args: &[String]) -> Result<Db, String> {
    let path = db_path(args)?;
    let db = Db::open(&path).map_err(|e| e.to_string())?;
    migrate(&db).map_err(|e| e.to_string())?;
    Ok(db)
}

/// 取子命令：跳过每一个 `--flag value` 对，第一个剩下的裸 token 就是命令。
///
/// 早先的实现取「第一个不以 `/` 开头、不含 `=` 的参数」，于是 `--db rel/x.db
/// cmd` 会把相对路径当成命令 —— 绝对路径时才碰巧对。参数解析不能依赖值的形状。
fn cmd(args: &[String]) -> Result<&str, String> {
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a.starts_with("--") {
            // `--flag value` 或 `--flag`（布尔开关，无值）
            if args.get(i + 1).map(|v| !v.starts_with("--")).unwrap_or(false) {
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        return Ok(a.as_str());
    }
    Err("缺少子命令".to_string())
}

fn run(args: &[String]) -> Result<(), String> {
    let c = cmd(args)?;
    match c {
        "seed-template" => {
            let db = open(args)?;
            let name = opt(args, "--name").unwrap_or("胃病随访");
            let nodes: Vec<i32> = opt(args, "--nodes")
                .unwrap_or("30,90,180")
                .split(',')
                .filter_map(|s| s.trim().parse().ok())
                .collect();
            let tpl = TemplateRepo::new(&db)
                .create(name, None)
                .or_else(|_| {
                    TemplateRepo::new(&db)
                        .find_by_name(name)
                        .map(|t| t.unwrap().uuid)
                        .map_err(|e| format!("{e:?}"))
                })
                .map_err(|e| format!("{e}"))?;
            for (i, n) in nodes.iter().enumerate() {
                let _ = TemplateRepo::new(&db).add_node(tpl, (i + 1) as i32, *n, TaskKind::Symptom);
            }
            println!("{{\"template\":\"{tpl}\",\"nodes\":{}}}", nodes.len());
        }
        "import-csv" => import_csv(args)?,
        "triage-csv" => triage_csv(args)?,
        "list" => list_cmd(args)?,        "search" => search_cmd(args)?,
        "set-next-visit" => set_next_visit_cmd(args)?,

        "explain" => explain_cmd(args)?,
        "register" => register_cmd(args)?,
        "count" => count_cmd(args)?,
        "backup" => backup_cmd(args)?,
        "restore" => restore_cmd(args)?,
        "clear" => clear_cmd(args)?,
        "month-stats" => month_stats_cmd(args)?,
        "export" => export_cmd(args)?,
        "verify-task" => verify_cmd(args)?,
        "datadir" => {
            let d = data_dir().map_err(|e| e.to_string())?;
            println!("{{\"data_dir\":\"{}\"}}", d.display());
        }
        other => return Err(format!("未知子命令 `{other}`")),
    }
    Ok(())
}

// ---- 导入 ----

/// 读输入表：按后缀分派到 xlsx 或 csv。
///
/// 这是 `reader` 的唯一入口 —— 换格式只影响本函数，映射/规范化/分拣/提交/
/// 回执全都不动。xlsx 走本项目自带的 zip+xml 实现（`crate::xlsx`）。
fn read_table(path: &str) -> Result<(Vec<String>, Vec<RawRow>), String> {
    let ext = std::path::Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "xlsx" | "xls" => {
            // calamine 负责解包：表头识别、行号保留都在 read_sheet 里，
            // 与 CSV 分支产出同一个 (headers, rows)。
            let sheet = folu_core::domain::import::read_sheet(std::path::Path::new(path))
                .map_err(|e| e.to_string())?;
            Ok((sheet.headers, sheet.rows))
        }
        _ => read_csv(path),
    }
}

/// 读 CSV（表头一行 + 数据行）。
fn read_csv(path: &str) -> Result<(Vec<String>, Vec<RawRow>), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let text = text.trim_start_matches('\u{feff}');
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let header_line = lines.next().ok_or("CSV 为空")?;
    let headers = split_csv(header_line);
    let rows = lines
        .enumerate()
        .map(|(i, l)| RawRow { excel_line: i + 2, cells: split_csv(l) })
        .collect();
    Ok((headers, rows))
}

fn split_csv(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cell = String::new();
    let mut in_q = false;
    let mut it = line.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' if in_q => {
                if it.peek() == Some(&'"') {
                    cell.push('"');
                    it.next();
                } else {
                    in_q = false;
                }
            }
            '"' => in_q = true,
            ',' if !in_q => out.push(std::mem::take(&mut cell)),
            other => cell.push(other),
        }
    }
    out.push(cell);
    out
}

/// 只读探测：模板是否存在 + 就诊是否已存在（走真实库）。
struct DbLookup<'a> {
    db: &'a Db,
}

impl<'a> Lookup for DbLookup<'a> {
    fn find_visit_seq(&self, patient_key: &str, date: Date, kind: &str) -> Option<i32> {
        // patient_key 是手机号或「姓名|生日」
        let sql = if patient_key.contains('|') {
            "SELECT v.seq_no FROM visit v JOIN patient p ON p.uuid=v.patient_uuid \
             WHERE p.name = ? AND p.birth_date = ? AND v.visit_date = ? AND v.visit_type = ? \
             AND v.deleted_at IS NULL AND p.deleted_at IS NULL LIMIT 1"
        } else {
            "SELECT v.seq_no FROM visit v JOIN patient p ON p.uuid=v.patient_uuid \
             WHERE p.phone = ? AND v.visit_date = ? AND v.visit_type = ? \
             AND v.deleted_at IS NULL AND p.deleted_at IS NULL LIMIT 1"
        };
        let (a, b) = match patient_key.split_once('|') {
            Some((n, b)) => (n.to_string(), Some(b.to_string())),
            None => (patient_key.to_string(), None),
        };
        let params = match b {
            Some(birth) => vec![
                Value::Text(a),
                Value::Text(birth),
                Value::Text(date.to_string()),
                Value::Text(kind.to_string()),
            ],
            None => vec![
                Value::Text(a),
                Value::Text(date.to_string()),
                Value::Text(kind.to_string()),
            ],
        };
        self.db
            .query_one(sql, &params)
            .ok()
            .flatten()
            .and_then(|r| r[0].as_int())
            .map(|n| n as i32)
    }

    fn template_exists(&self, name: &str) -> bool {
        TemplateRepo::new(self.db)
            .find_by_name(name)
            .ok()
            .flatten()
            .is_some()
    }
}

/// 任务生成器：把 triage 出来的行变成真实任务。
struct RealPlanner<'a> {
    /// 基准日固定取就诊日期 —— 导入时还没有回访记录，
    /// 「按计划/按实际」的差异从第一次登记起才存在。
    db: &'a Db,
}

impl<'a> folu_core::domain::import::commit::TaskPlanner for RealPlanner<'a> {
    fn plan(&self, visit_uuid: Uuid, template_name: &str) -> Result<Vec<NewTask>, String> {
        let repo = TemplateRepo::new(self.db);
        let tpl = repo
            .find_by_name(template_name)
            .map_err(|e| format!("{e:?}"))?
            .ok_or_else(|| format!("模板「{template_name}」不存在"))?;
        let nodes = repo.nodes(tpl.uuid).map_err(|e| format!("{e:?}"))?;
        if nodes.is_empty() {
            return Ok(Vec::new());
        }
        // 基准日 = 就诊日期
        let visit_date: String = self
            .db
            .query_one(
                "SELECT visit_date FROM visit WHERE uuid = ?",
                &[Value::Text(visit_uuid.to_string())],
            )
            .map_err(|e| e.to_string())?
            .and_then(|r| r[0].as_text().map(|s| s.to_string()))
            .ok_or("就诊不存在")?;
        let base = Date::parse(&visit_date).map_err(|e| e.to_string())?;
        let drafts = generate(&GenerateRequest {
            template_uuid: tpl.uuid,
            template_name: &tpl.name,
            nodes: &nodes,
            visit_date: base,
            base_date: None,
            overrides: vec![],
        })
        .map_err(|e| e.to_string())?;
        Ok(drafts.iter().map(|d| d.to_new_task(visit_uuid, tpl.uuid)).collect())
    }
}

fn triage_csv(args: &[String]) -> Result<(), String> {
    let db = open(args)?;
    let file = opt(args, "--file").ok_or("缺少 --file")?;
    let (headers, rows) = read_table(file)?;
    let map = map_headers(&headers).map_err(|e| e.to_string())?;
    let tpl = opt(args, "--template");
    let t = triage_with_template(&rows, &map, &DbLookup { db: &db }, tpl);

    let mut receipt = String::new();
    for e in &t.errors {
        for err in &e.errors {
            receipt.push_str(&format!("{}\t{}\n", e.line, err));
        }
    }
    println!(
        "{{\"total\":{},\"valid\":{},\"errors\":{},\"conflicts\":{}}}",
        rows.len(),
        t.valid.len(),
        t.errors.len(),
        t.conflicts.len()
    );
    if !receipt.is_empty() {
        eprintln!("{}", receipt.trim_end());
    }
    Ok(())
}

fn import_csv(args: &[String]) -> Result<(), String> {
    let db = open(args)?;
    let file = opt(args, "--file").ok_or("缺少 --file")?;
    let (headers, rows) = read_table(file)?;
    let map = map_headers(&headers).map_err(|e| e.to_string())?;
    let tpl = opt(args, "--template");
    let t = triage_with_template(&rows, &map, &DbLookup { db: &db }, tpl);

    // 冲突策略：默认全部待决（不静默）；--decide skip|overwrite|create-new + --global-overwrite
    let mut conf = Confirmations::default();
    if let Some(d) = opt(args, "--decide") {
        let decision = match d {
            "skip" => ConflictDecision::Skip,
            "overwrite" => ConflictDecision::Overwrite,
            "create-new" => ConflictDecision::CreateNew,
            other => return Err(format!("未知决策 `{other}`")),
        };
        for c in &t.conflicts {
            conf.by_line.insert(c.line, decision);
        }
    }
    if args.iter().any(|a| a == "--global-overwrite") {
        conf.global_overwrite = true;
    }
    let resolved = resolve(&t, &conf);

    let planner = RealPlanner { db: &db };
    match commit(&db, &resolved, rows.len(), &planner) {
        Ok(out) => {
            let csv = to_csv(&out.receipt);
            if let Some(p) = opt(args, "--receipt") {
                std::fs::write(p, csv).map_err(|e| e.to_string())?;
            }
            println!(
                "{{\"total\":{},\"written\":{},\"errors\":{},\"conflicts\":{},\"pending\":{}}}",
                rows.len(),
                out.receipt.written,
                t.errors.len(),
                t.conflicts.len(),
                resolved.pending.len()
            );
            Ok(())
        }
        Err(e) => {
            println!(
                "{{\"total\":{},\"written\":0,\"errors\":{},\"conflicts\":{},\"pending\":{},\"error\":\"{}\"}}",
                rows.len(),
                t.errors.len(),
                t.conflicts.len(),
                resolved.pending.len(),
                e.to_string().replace('"', "'")
            );
            Err(e.to_string())
        }
    }
}

// ---- 清单 / 推导 / 登记 ----

fn today_arg(args: &[String]) -> Result<Date, String> {
    match opt(args, "--today") {
        Some(s) => Date::parse(s).map_err(|e| e.to_string()),
        None => Ok(Date::today_local()),
    }
}

fn list_cmd(args: &[String]) -> Result<(), String> {
    let db = open(args)?;
    let today = today_arg(args)?;
    let horizon: u32 = opt(args, "--horizon").and_then(|s| s.parse().ok()).unwrap_or(7);
    let l = list(&TaskRepo::new(&db), today, horizon).map_err(|e| format!("{e:?}"))?;
    let names = |v: &Vec<folu_core::store::task::TaskView>| -> String {
        v.iter()
            .map(|t| format!("\"{}\"", t.patient_name))
            .collect::<Vec<_>>()
            .join(",")
    };
    println!(
        "{{\"today\":[{}],\"overdue\":[{}],\"upcoming\":[{}],\"queue\":[{}],\"queue_len\":{},\"disjoint\":{}}}",
        names(&l.today),
        names(&l.overdue),
        names(&l.upcoming),
        names(&l.queue),
        l.queue.len(),
        l.is_disjoint()
    );
    Ok(())
}

fn facts_of(db: &Db, task: Uuid) -> Result<TaskFacts, String> {
    let t = TaskRepo::new(db).get(task).map_err(|e| format!("{e:?}"))?.ok_or("任务不存在")?;
    Ok(TaskFacts {
        base_date: t.base_date,
        offset_days: t.offset_days,
        due_date: t.due_date,
        base_mode: t.base_mode,
        origin: None,
    })
}

/// 检索患者（与 `commands::search_page` 同一实现）：输出每行的 `next_due_date`。
fn search_cmd(args: &[String]) -> Result<(), String> {
    let db = open(args)?;
    let filter = Filter {
        name_like: opt(args, "--name").map(|s| s.to_string()),
        ..Default::default()
    };
    let page = folu_core::commands::search_page(&db, &filter, 0, 50)
        .map_err(|e| format!("{e:?}"))?;
    let rows: Vec<String> = page
        .rows
        .iter()
        .map(|r| {
            let next = match &r.next_due_date {
                Some(d) => format!("\"{d}\""),
                None => "null".to_string(),
            };
            format!(
                "{{\"patient_uuid\":\"{}\",\"name\":\"{}\",\"next_due_date\":{next}}}",
                r.patient_uuid, r.name
            )
        })
        .collect();
    println!("{{\"total\":{},\"rows\":[{}]}}", page.total, rows.join(","));
    Ok(())
}

/// 平台录入回访时间：改期该患者最早一条待办任务（`commands::set_next_visit`）。
fn set_next_visit_cmd(args: &[String]) -> Result<(), String> {
    let db = open(args)?;
    let input = folu_core::commands::SetNextVisitInput {
        patient_uuid: opt(args, "--patient").ok_or("缺少 --patient")?.to_string(),
        next_visit: opt(args, "--date").ok_or("缺少 --date")?.to_string(),
    };
    let out = folu_core::commands::set_next_visit(&db, &input, today_arg(args)?)
        .map_err(|e| format!("{e:?}"))?;
    println!(
        "{{\"task\":\"{}\",\"original_due\":\"{}\",\"due_date\":\"{}\",\"explain\":\"{}\"}}",
        out.task_uuid,
        out.original_due,
        out.due_date,
        out.explain.replace('"', "'")
    );
    Ok(())
}

fn explain_cmd(args: &[String]) -> Result<(), String> {
    let db = open(args)?;
    let task = Uuid::parse(opt(args, "--task").ok_or("缺少 --task")?).ok_or("task 不是合法 UUID")?;
    let facts = facts_of(&db, task)?;
    let t = TaskRepo::new(&db).get(task).map_err(|e| format!("{e:?}"))?.unwrap();
    let rows: Vec<RescheduleRow> = db
        .query_all(
            "SELECT original_date, new_date, reason FROM task_reschedule WHERE task_uuid = ? AND deleted_at IS NULL ORDER BY changed_at",
            &[Value::Text(task.to_string())],
        )
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|r| RescheduleRow {
            original_date: r[0].as_text().and_then(|s| Date::parse(s).ok()).unwrap(),
            new_date: r[1].as_text().and_then(|s| Date::parse(s).ok()).unwrap(),
            reason: r[2].as_text().map(|s| s.to_string()),
        })
        .collect();
    let e = explain(&facts, &t.template_name, t.node_seq, &rows);
    let ok = verify(&facts).is_ok();
    println!(
        "{{\"rendered\":\"{}\",\"reschedules\":{},\"equation_holds\":{}}}",
        e.rendered.replace('"', "'"),
        e.reschedules.len(),
        ok
    );
    Ok(())
}

fn verify_cmd(args: &[String]) -> Result<(), String> {
    let db = open(args)?;
    let task = Uuid::parse(opt(args, "--task").ok_or("缺少 --task")?).ok_or("task 不是合法 UUID")?;
    let facts = facts_of(&db, task)?;
    match verify(&facts) {
        Ok(()) => {
            println!("{{\"ok\":true,\"expected\":\"{}\",\"actual\":\"{}\"}}", facts.due_date, facts.due_date);
            Ok(())
        }
        Err(e) => {
            println!(
                "{{\"ok\":false,\"expected\":\"{}\",\"actual\":\"{}\"}}",
                e.expected, e.actual
            );
            Err(e.to_string())
        }
    }
}

fn register_cmd(args: &[String]) -> Result<(), String> {
    // 走**共用的用例层**（`folu_core::commands::register_followup`）：
    // CLI 与桌面外壳必须是同一套编排，否则「CLI 验过了、界面走另一条路」。
    let db = open(args)?;
    let task = opt(args, "--task").ok_or("缺少 --task")?.to_string();
    let contact = opt(args, "--contact").ok_or("缺少 --contact")?.to_string();
    let status = opt(args, "--status").unwrap_or("connected").to_string();
    let feedback = opt(args, "--feedback").map(|s| s.to_string());
    let symptom = opt(args, "--symptom").map(|s| s.to_string());
    let yes_no = |flag: &str| -> Result<Option<bool>, String> {
        match opt(args, flag) {
            None => Ok(None),
            Some("yes") => Ok(Some(true)),
            Some("no") => Ok(Some(false)),
            Some(other) => Err(format!("{flag} 只接受 yes|no：{other}")),
        }
    };
    let hp_tested = yes_no("--hp-tested")?;
    let hp_result = opt(args, "--hp-result").map(|s| s.to_string());
    let biopsy_done = yes_no("--biopsy-done")?;
    let biopsy_result = opt(args, "--biopsy-result").map(|s| s.to_string());
    let end_after_visit = args.iter().any(|a| a == "--end");
    let base_mode = opt(args, "--base-mode").unwrap_or("actual").to_string();

    // 下次回访时间：--next-visit <日期>，或 --next-n <n> --next-unit day|week|month
    let next_visit = if let Some(v) = opt(args, "--next-visit") {
        Some(v.to_string())
    } else if let Some(n) = opt(args, "--next-n") {
        let n: i32 = n.parse().map_err(|_| format!("--next-n 不是整数：{n}"))?;
        let unit_days: i32 = match opt(args, "--next-unit").unwrap_or("day") {
            "day" => 1,
            "week" => 7,
            "month" => 30,
            other => return Err(format!("未知单位 `{other}`（day|week|month）")),
        };
        let base = Date::parse(&contact).map_err(|e| e.to_string())?;
        Some(base.add_days((n * unit_days) as i64).to_string())
    } else {
        None
    };

    let input = folu_core::commands::RegisterInput {
        task_uuid: task,
        contact_date: contact,
        status,
        channel: "phone".into(),
        symptom,
        adherence: None,
        need_revisit: None,
        feedback,
        hp_tested,
        hp_result,
        biopsy_done,
        biopsy_result,
        next_visit,
        end_after_visit,
        base_mode,
    };
    let out = folu_core::commands::register_followup(&db, &input, Date::today_local())
        .map_err(|e| format!("{e:?}"))?;
    println!(
        "{{\"record\":\"{}\",\"next_due\":\"{}\",\"branch\":\"{}\",\"explain\":\"{}\"}}",
        out.record_uuid,
        out.next_due.clone().unwrap_or_else(|| "none".into()),
        out.branch,
        out.explain.replace('"', "'")
    );
    Ok(())
}

// ---- 计数 / 备份 / 统计 / 导出 ----

fn count_cmd(args: &[String]) -> Result<(), String> {
    let db = open(args)?;
    let counts = all_counts(&db).map_err(|e| e.to_string())?;
    let body = counts
        .iter()
        .map(|(t, n)| format!("\"{t}\":{n}"))
        .collect::<Vec<_>>()
        .join(",");
    println!("{{{body}}}");
    Ok(())
}

fn backup_cmd(args: &[String]) -> Result<(), String> {
    let path = db_path(args)?;
    let db = Db::open(&path).map_err(|e| e.to_string())?;
    let out = opt(args, "--out").ok_or("缺少 --out")?;
    let pass = opt(args, "--passphrase").ok_or("缺少 --passphrase")?;
    let meta = create_backup(&db, std::path::Path::new(&path), std::path::Path::new(out), pass)
        .map_err(|e| e.to_string())?;
    println!(
        "{{\"out\":\"{}\",\"schema_version\":{},\"created_at\":\"{}\"}}",
        out, meta.schema_version, meta.created_at
    );
    Ok(())
}

fn restore_cmd(args: &[String]) -> Result<(), String> {
    let path = db_path(args)?;
    let from = opt(args, "--from").ok_or("缺少 --from")?;
    let pass = opt(args, "--passphrase").ok_or("缺少 --passphrase")?;
    match restore_backup(std::path::Path::new(&path), std::path::Path::new(from), pass) {
        Ok(meta) => {
            println!("{{\"restored\":true,\"schema_version\":{}}}", meta.schema_version);
            Ok(())
        }
        Err(e) => {
            println!("{{\"restored\":false,\"reason\":\"{}\"}}", e.to_string().replace('"', "'"));
            Err(e.to_string())
        }
    }
}

fn clear_cmd(args: &[String]) -> Result<(), String> {
    let db = open(args)?;
    let confirmed = args.iter().any(|a| a == "--yes");
    match clear_all_data(&db, confirmed) {
        Ok(()) => {
            println!("{{\"cleared\":true}}");
            Ok(())
        }
        Err(e) => {
            println!("{{\"cleared\":false,\"reason\":\"{}\"}}", e.to_string().replace('"', "'"));
            Err(e.to_string())
        }
    }
}

fn month_stats_cmd(args: &[String]) -> Result<(), String> {
    let db = open(args)?;
    let any = Date::parse(opt(args, "--month").ok_or("缺少 --month")?).map_err(|e| e.to_string())?;
    let today = today_arg(args)?;
    let s = month_stats(&db, any, today).map_err(|e| e.to_string())?;
    let d = distribution(&db, any).map_err(|e| e.to_string())?;
    println!(
        "{{\"due\":{},\"visited\":{},\"not_visited\":{},\"lost\":{},\"connect_rate\":{},\"by_connect\":{}}}",
        s.due,
        s.visited,
        s.not_visited,
        s.lost,
        s.connect_rate,
        d.by_connect.len()
    );
    Ok(())
}

fn export_cmd(args: &[String]) -> Result<(), String> {
    let db = open(args)?;
    let out = opt(args, "--out").ok_or("缺少 --out")?;
    let pending = args.iter().any(|a| a == "--pending");
    let path = std::path::Path::new(out);

    // 格式：显式 `--format csv|xlsx` 优先，否则按后缀推断，再否则 CSV。
    let format = match opt(args, "--format") {
        Some("xlsx") => Format::Xlsx,
        Some("csv") => Format::Csv,
        Some(other) => return Err(format!("未知导出格式 `{other}`")),
        None => Format::from_path(path).unwrap_or(Format::Csv),
    };

    let n = if pending {
        export_pending_as(&db, &Filter::default(), today_arg(args)?, path, format)
            .map_err(|e| e.to_string())?
    } else {
        export_records(&db, &ExportRequest { filter: Filter::default(), format }, path)
            .map_err(|e| e.to_string())?
    };
    println!(
        "{{\"rows\":{},\"out\":\"{}\",\"format\":\"{}\"}}",
        n,
        out,
        match format {
            Format::Csv => "csv",
            Format::Xlsx => "xlsx",
        }
    );
    Ok(())
}

// 让未直接使用的助手函数不被判为死代码：它们供后续 UI 接入。
#[allow(dead_code)]
fn _helpers() {
    let _ = (norm_text, norm_date, norm_gender, norm_opt_date, norm_opt_phone);
    let _ = (NoTasks, PatientRepo::new, Gender::Male, MergePolicy::Skip);
    let _ = (NewPatient { patient_no: None, name: String::new(), gender: Gender::Unknown, birth_date: None, phone: None, medical_no: None, note: None }, TaskStatus::Pending);
    let _ = VisitRepo::new;
    let _: Option<NewVisit> = None;
}
