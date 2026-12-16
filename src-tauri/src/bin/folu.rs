//! `folu` 命令行出口 —— 命令层的最小实现，也是 harness 的驱动入口。
//!
//! 每个子命令 = 一次用例调用，输出 JSON（一行一个键值对象）或直接给出结论。
//! 它只做「参数翻译 + 结果序列化」，业务判断全在 `folu_core` 里。

use folu_core::date::Date;
use folu_core::domain::export::{export_pending_as, export_records, ExportRequest, Format};
use folu_core::domain::followup::{list, plan_next, validate, Branch, RecordDraft};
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
use folu_core::store::record::{Channel, ConnectStatus, RegisterRequest};
use folu_core::store::sqlite::{Db, Value};
use folu_core::store::task::{BaseMode, NewTask, TaskRepo, TaskStatus};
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
        "list" => list_cmd(args)?,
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
        "{{\"today\":[{}],\"overdue\":[{}],\"upcoming\":[{}],\"disjoint\":{}}}",
        names(&l.today),
        names(&l.overdue),
        names(&l.upcoming),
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
    let db = open(args)?;
    let task = Uuid::parse(opt(args, "--task").ok_or("缺少 --task")?).ok_or("task 不是合法 UUID")?;
    let status = match opt(args, "--status").unwrap_or("connected") {
        "connected" => ConnectStatus::Connected,
        "unreachable" => ConnectStatus::Unreachable,
        "wrong-number" | "wrong_number" => ConnectStatus::WrongNumber,
        "refused" => ConnectStatus::Refused,
        other => return Err(format!("未知接通状态 `{other}`")),
    };
    let contact = Date::parse(opt(args, "--contact").ok_or("缺少 --contact")?)
        .map_err(|e| e.to_string())?;
    let end = args.iter().any(|a| a == "--end");
    let feedback = opt(args, "--feedback").map(|s| s.to_string());
    let symptom = opt(args, "--symptom").map(|s| s.to_string());
    let base_mode = match opt(args, "--base-mode").unwrap_or("actual") {
        "plan" => BaseMode::Plan,
        _ => BaseMode::Actual,
    };

    let draft = RecordDraft {
        task_uuid: task,
        contact_date: contact,
        channel: Channel::Phone,
        connect_status: status,
        symptom: symptom.clone(),
        adherence: None,
        need_revisit: None,
        feedback: feedback.clone(),
    };
    validate(&draft, Date::today_local()).map_err(|e| e.to_string())?;

    let facts = facts_of(&db, task)?;
    let t = TaskRepo::new(&db).get(task).map_err(|e| format!("{e:?}"))?.unwrap();
    // 下一节点：当前 node_seq + 1
    let nodes = TemplateRepo::new(&db).nodes(t.template_uuid).map_err(|e| format!("{e:?}"))?;
    let next_node = nodes.iter().find(|n| n.seq > t.node_seq).cloned();

    // 关键分岔：模板若在导入时已预生成全部节点（FR-004），本节点的「下一任务」
    // 已经存在于库中 —— 此时登记只负责关掉当前任务，**不再新建**，
    // 否则会撞 `ux_task_business`（同一 visit+template+node_seq）。
    // 只有当链条要超出模板已有节点时（开放式随访）才真正新建。
    let next_already_exists = match &next_node {
        Some(n) => db
            .count(
                "SELECT COUNT(*) FROM task WHERE visit_uuid = ? AND template_uuid = ? \
                 AND node_seq = ? AND status = 'pending' AND deleted_at IS NULL",
                &[
                    Value::Text(t.visit_uuid.to_string()),
                    Value::Text(t.template_uuid.to_string()),
                    Value::Int(n.seq as i64),
                ],
            )
            .unwrap_or(0)
            > 0,
        None => false,
    };

    let info = if next_already_exists {
        // 已存在：只回显它，不生成
        let existing_due: Option<String> = db
            .query_one(
                "SELECT due_date FROM task WHERE visit_uuid = ? AND template_uuid = ? \
                 AND node_seq = ? AND status = 'pending' AND deleted_at IS NULL LIMIT 1",
                &[
                    Value::Text(t.visit_uuid.to_string()),
                    Value::Text(t.template_uuid.to_string()),
                    Value::Int(next_node.as_ref().map(|n| n.seq).unwrap_or(0) as i64),
                ],
            )
            .ok()
            .flatten()
            .and_then(|r| r[0].as_text().map(|s| s.to_string()));
        existing_due.map(|d| folu_core::domain::followup::NextInfo {
            due_date: Date::parse(&d).unwrap_or(t.due_date),
            explain: format!("下一节点任务已在生成时建好（{d}），本次只关掉当前任务"),
            branch: Branch::Next,
        })
    } else {
        plan_next(
            &draft,
            facts.due_date,
            next_node.as_ref().map(|n| n.seq).unwrap_or(t.node_seq + 1),
            next_node.as_ref().map(|n| n.task_kind.clone()).unwrap_or(TaskKind::Symptom),
            next_node.as_ref().map(|n| n.offset_days).unwrap_or(1),
            base_mode,
            end,
        )
    };

    let next_task: Option<NewTask> = if next_already_exists {
        None
    } else {
        match &info {
        None => None,
        Some(i) => Some(NewTask {
            visit_uuid: t.visit_uuid,
            template_uuid: t.template_uuid,
            template_name: t.template_name.clone(),
            node_seq: next_node.as_ref().map(|n| n.seq).unwrap_or(t.node_seq + 1),
            offset_days: match i.branch {
                Branch::Redial => 1,
                _ => next_node.as_ref().map(|n| n.offset_days).unwrap_or(1),
            },
            base_date: i.due_date.add_days(-(match i.branch {
                Branch::Redial => 1,
                _ => next_node.as_ref().map(|n| n.offset_days).unwrap_or(1),
            } as i64)),
            base_mode,
            due_date: i.due_date,
            task_kind: next_node.as_ref().map(|n| n.task_kind.clone()).unwrap_or(TaskKind::Symptom),
            origin: Some(match i.branch {
                Branch::Redial => "redial".into(),
                _ => "next".into(),
            }),
            }),
        }
    };

    let req = RegisterRequest {
        task_uuid: task,
        contact_date: contact,
        channel: Channel::Phone,
        connect_status: status,
        symptom: if status.is_connected() { symptom } else { None },
        adherence: None,
        need_revisit: None,
        feedback: if status.is_connected() { feedback } else { None },
    };
    match folu_core::store::record::register_followup(&db, &req, next_task.as_ref()) {
        Ok(out) => {
            println!(
                "{{\"record\":\"{}\",\"next_due\":\"{}\",\"branch\":\"{}\"}}",
                out.record_uuid,
                info.as_ref().map(|i| i.due_date.to_string()).unwrap_or_else(|| "none".into()),
                match info.as_ref().map(|i| i.branch) {
                    None => "end",
                    Some(Branch::Next) => "next",
                    Some(Branch::Redial) => "redial",
                    Some(Branch::End) => "end",
                }
            );
            Ok(())
        }
        Err(e) => Err(e.to_string()),
    }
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
