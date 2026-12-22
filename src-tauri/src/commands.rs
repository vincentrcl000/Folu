//! 用例层：CLI 与桌面外壳共用的**一套**实现。
//!
//! 为什么单独成模块：命令层（CLI 的 `run` 与 Tauri 的 `#[tauri::command]`）
//! 只该做「参数翻译 + 结果序列化」。一旦两个入口各自实现一遍业务编排，
//! 就会出现「CLI 验过了、界面走的是另一条路」——那正是最难发现的缺陷形态。
//!
//! 所有函数只依赖 `&Db`，不读环境、不读时钟（「今天」由调用方传入）。

use serde::{Deserialize, Serialize};

use crate::date::Date;
use crate::domain::export::{export_pending_as, export_records, ExportRequest, Format};
use crate::domain::followup::{list, validate, RecordDraft};
use crate::domain::import::commit::{
    commit, resolve, to_csv, Confirmations, ConflictDecision,
};
use crate::domain::import::validate::{map_headers, triage_with_template, Lookup, RawRow};
use crate::domain::query::Filter;
use crate::domain::stats::{distribution, month_stats};
use crate::store::migrate::all_counts;
use crate::store::patient::MergePolicy;
use crate::store::record::{Channel, ConnectStatus, RegisterRequest};
use crate::store::sqlite::{Db, Value};
use crate::store::task::{BaseMode, NewTask, TaskRepo, TaskView};
use crate::store::template::{TaskKind, TemplateRepo};
use crate::uuid::Uuid;

// ---------- DTO ----------

#[derive(Serialize, Clone)]
pub struct TaskCardDto {
    pub uuid: String,
    pub patient_uuid: String,
    pub patient_name: String,
    pub phone: Option<String>,
    pub visit_date: String,
    pub due_date: String,
    pub days_overdue: i64,
    pub template_name: String,
    pub node_seq: i32,
    pub task_kind: String,
    pub status: String,
    // v2：真表的四列
    pub patient_no: Option<String>,
    pub outpatient_no: Option<String>,
    pub report_date: Option<String>,
    pub report_conclusion: Option<String>,
}

#[derive(Serialize, Clone)]
pub struct TaskListDto {
    pub today: Vec<TaskCardDto>,
    pub overdue: Vec<TaskCardDto>,
    pub upcoming: Vec<TaskCardDto>,
    /// 回访队列：全部 pending 按 due_date 升序（含 7 天以外的未来任务）。
    pub queue: Vec<TaskCardDto>,
    /// 三桶是否两两不相交（INV-4 的运行时自检，界面可据此显示健康标记）。
    pub disjoint: bool,
}

#[derive(Serialize, Clone)]
pub struct RowErrorDto {
    pub line: usize,
    pub column: Option<String>,
    pub raw_value: String,
    pub reason: String,
}

#[derive(Serialize, Clone)]
pub struct ImportPreviewDto {
    pub total: usize,
    pub valid: usize,
    pub errors: usize,
    pub conflicts: usize,
    pub pending: usize,
    pub error_lines: Vec<RowErrorDto>,
    pub conflict_lines: Vec<usize>,
}

#[derive(Serialize, Clone)]
pub struct ImportResultDto {
    pub total: usize,
    pub written: usize,
    pub errors: usize,
    pub conflicts: usize,
    pub pending: usize,
    pub receipt_csv: String,
}

#[derive(Serialize, Clone)]
pub struct MonthStatsDto {
    pub due: usize,
    pub visited: usize,
    pub not_visited: usize,
    pub lost: usize,
    pub connect_rate: f64,
    pub by_connect: Vec<(String, usize)>,
    pub by_template: Vec<(String, usize)>,
    pub caliber: String,
}

#[derive(Serialize, Clone)]
pub struct CountsDto {
    pub patient: i64,
    pub visit: i64,
    pub template: i64,
    pub template_node: i64,
    pub task: i64,
    pub record: i64,
    pub task_reschedule: i64,
    pub local_reminder_state: i64,
}

#[derive(Serialize, Clone)]
pub struct SaveResultDto {
    pub record_uuid: String,
    pub next_due: Option<String>,
    pub branch: String,
    pub explain: String,
}

#[derive(Serialize, Clone)]
pub struct BackupInfoDto {
    pub path: String,
    pub schema_version: i32,
    pub created_at: String,
}

// ---------- 错误 ----------

#[derive(Debug, Serialize)]
pub struct UseCaseError {
    pub code: String,
    pub message: String,
}

impl UseCaseError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        UseCaseError { code: code.into(), message: message.into() }
    }
}

impl std::fmt::Display for UseCaseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}", self.code, self.message)
    }
}

impl std::error::Error for UseCaseError {}

pub type UcResult<T> = std::result::Result<T, UseCaseError>;

fn parse_date(s: &str, field: &str) -> UcResult<Date> {
    Date::parse(s).map_err(|_| UseCaseError::new("bad_date", format!("{field} 不是合法日期：{s}")))
}

// ---------- 清单 ----------

fn to_card(t: &TaskView, today: Date) -> TaskCardDto {
    TaskCardDto {
        uuid: t.uuid.to_string(),
        patient_uuid: t.patient_uuid.to_string(),
        patient_name: t.patient_name.clone(),
        phone: t.phone.clone(),
        visit_date: t.visit_date.to_string(),
        due_date: t.due_date.to_string(),
        days_overdue: today.days_since(t.due_date),
        template_name: t.template_name.clone(),
        node_seq: t.node_seq,
        task_kind: match t.task_kind {
            TaskKind::Symptom => "symptom",
            TaskKind::Recheck => "recheck",
            TaskKind::Revisit => "revisit",
        }
        .into(),
        status: t.status.as_str().to_string(),
        patient_no: t.patient_no.clone(),
        outpatient_no: t.outpatient_no.clone(),
        report_date: t.report_date.map(|d| d.to_string()),
        report_conclusion: t.report_conclusion.clone(),
    }
}

pub fn task_list(db: &Db, today: Date, horizon_days: u32) -> UcResult<TaskListDto> {
    let l = list(&TaskRepo::new(db), today, horizon_days)
        .map_err(|e| UseCaseError::new("list", e.to_string()))?;
    Ok(TaskListDto {
        today: l.today.iter().map(|t| to_card(t, today)).collect(),
        overdue: l.overdue.iter().map(|t| to_card(t, today)).collect(),
        upcoming: l.upcoming.iter().map(|t| to_card(t, today)).collect(),
        queue: l.queue.iter().map(|t| to_card(t, today)).collect(),
        disjoint: l.is_disjoint(),
    })
}

// ---------- 导入 ----------

/// 只读探测：走真实库。
pub struct DbLookup<'a> {
    pub db: &'a Db,
}

impl<'a> Lookup for DbLookup<'a> {
    fn find_visit_seq(&self, patient_key: &str, date: Date, kind: &str) -> Option<i32> {
        if let Some(no) = patient_key.strip_prefix("no:") {
            let sql = "SELECT v.seq_no FROM visit v JOIN patient p ON p.uuid=v.patient_uuid \
                 WHERE p.patient_no = ? AND v.visit_date = ? AND v.visit_type = ? \
                 AND v.deleted_at IS NULL AND p.deleted_at IS NULL LIMIT 1";
            let params = vec![
                Value::Text(no.to_string()),
                Value::Text(date.to_string()),
                Value::Text(kind.to_string()),
            ];
            return self
                .db
                .query_one(sql, &params)
                .ok()
                .flatten()
                .and_then(|r| r[0].as_int())
                .map(|n| n as i32);
        }

        let (a, birth) = match patient_key.split_once('|') {
            Some((n, b)) => (n.to_string(), Some(b.to_string())),
            None => (patient_key.to_string(), None),
        };
        let sql = if birth.is_some() {
            "SELECT v.seq_no FROM visit v JOIN patient p ON p.uuid=v.patient_uuid \
             WHERE p.name = ? AND p.birth_date = ? AND v.visit_date = ? AND v.visit_type = ? \
             AND v.deleted_at IS NULL AND p.deleted_at IS NULL LIMIT 1"
        } else {
            "SELECT v.seq_no FROM visit v JOIN patient p ON p.uuid=v.patient_uuid \
             WHERE p.phone = ? AND v.visit_date = ? AND v.visit_type = ? \
             AND v.deleted_at IS NULL AND p.deleted_at IS NULL LIMIT 1"
        };
        let params = match birth {
            Some(b) => vec![
                Value::Text(a),
                Value::Text(b),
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

/// 任务生成器：把分诊结果变成真实任务。
pub struct RealPlanner<'a> {
    pub db: &'a Db,
    pub base_mode: BaseMode,
}

impl<'a> crate::domain::import::commit::TaskPlanner for RealPlanner<'a> {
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
        let drafts = crate::domain::schedule::generate(&crate::domain::schedule::GenerateRequest {
            template_uuid: tpl.uuid,
            template_name: &tpl.name,
            nodes: &nodes,
            visit_date: base,
            base_date: None,
            overrides: vec![],
        })
        .map_err(|e| e.to_string())?;
        Ok(drafts
            .iter()
            .map(|d| d.to_new_task(visit_uuid, tpl.uuid))
            .collect())
    }
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConflictPolicy {
    /// 未决策：全部冲突行进 pending，提交会被拒。
    Undecided,
    Skip,
    Overwrite,
    CreateNew,
}

pub fn import_preview(
    db: &Db,
    headers: &[String],
    rows: &[RawRow],
    template: Option<&str>,
) -> UcResult<ImportPreviewDto> {
    let map = map_headers(headers).map_err(|e| UseCaseError::new("missing_column", e.to_string()))?;
    let t = triage_with_template(rows, &map, &DbLookup { db }, template);
    let resolved = resolve(&t, &Confirmations::default());
    Ok(ImportPreviewDto {
        total: rows.len(),
        valid: t.valid.len(),
        errors: t.errors.len(),
        conflicts: t.conflicts.len(),
        pending: resolved.pending.len(),
        error_lines: t
            .errors
            .iter()
            .flat_map(|e| {
                e.errors.iter().map(move |err| RowErrorDto {
                    line: e.line,
                    column: None,
                    raw_value: String::new(),
                    reason: err.to_string(),
                })
            })
            .collect(),
        conflict_lines: t.conflicts.iter().map(|c| c.line).collect(),
    })
}

pub fn import_commit(
    db: &Db,
    headers: &[String],
    rows: &[RawRow],
    policy: ConflictPolicy,
    template: Option<&str>,
) -> UcResult<ImportResultDto> {
    let map = map_headers(headers).map_err(|e| UseCaseError::new("missing_column", e.to_string()))?;
    let t = triage_with_template(rows, &map, &DbLookup { db }, template);

    let decision = match policy {
        ConflictPolicy::Undecided => None,
        ConflictPolicy::Skip => Some(ConflictDecision::Skip),
        ConflictPolicy::Overwrite => Some(ConflictDecision::Overwrite),
        ConflictPolicy::CreateNew => Some(ConflictDecision::CreateNew),
    };
    let mut conf = Confirmations::default();
    if let Some(d) = decision {
        for c in &t.conflicts {
            conf.by_line.insert(c.line, d);
        }
    }

    let resolved = resolve(&t, &conf);
    let planner = RealPlanner { db, base_mode: BaseMode::Actual };
    let out = commit(db, &resolved, rows.len(), &planner)
        .map_err(|e| UseCaseError::new("commit", e.to_string()))?;

    let csv_bytes = to_csv(&out.receipt);
    Ok(ImportResultDto {
        total: rows.len(),
        written: out.receipt.written,
        errors: t.errors.len(),
        conflicts: t.conflicts.len(),
        pending: resolved.pending.len(),
        receipt_csv: String::from_utf8_lossy(&csv_bytes).into_owned(),
    })
}

// ---------- 登记 ----------

pub struct RegisterInput {
    pub task_uuid: String,
    pub contact_date: String,
    pub status: String,
    pub channel: String,
    pub symptom: Option<String>,
    pub adherence: Option<String>,
    pub need_revisit: Option<bool>,
    pub feedback: Option<String>,
    /// 是否查 Hp（NULL / true 是 / false 否）
    pub hp_tested: Option<bool>,
    /// Hp 结果："positive" 阳性 / "negative" 阴性（仅 hp_tested=true 时允许）
    pub hp_result: Option<String>,
    /// 是否病检（NULL / true 是 / false 否）
    pub biopsy_done: Option<bool>,
    /// 病检结果自由文本（仅 biopsy_done=true 时允许）
    pub biopsy_result: Option<String>,
    /// 下次回访时间（YYYY-MM-DD）。两种填法（日历 / 数字+单位）在界面层归一到这个日期。
    pub next_visit: Option<String>,
    pub end_after_visit: bool,
    pub base_mode: String,
}

pub fn register_followup(db: &Db, input: &RegisterInput, today: Date) -> UcResult<SaveResultDto> {
    let task = Uuid::parse(&input.task_uuid)
        .ok_or_else(|| UseCaseError::new("bad_uuid", "任务 id 不是合法 UUID"))?;
    let contact = parse_date(&input.contact_date, "回访日期")?;
    let status = match input.status.as_str() {
        "connected" => ConnectStatus::Connected,
        "unreachable" => ConnectStatus::Unreachable,
        "wrong_number" | "wrong-number" => ConnectStatus::WrongNumber,
        "refused" => ConnectStatus::Refused,
        other => return Err(UseCaseError::new("bad_status", format!("未知接通状态：{other}"))),
    };
    let channel = match input.channel.as_str() {
        "phone" => Channel::Phone,
        "sms" => Channel::Sms,
        "wechat" => Channel::WeChat,
        "visit" => Channel::Visit,
        other => return Err(UseCaseError::new("bad_channel", format!("未知回访方式：{other}"))),
    };
    let base_mode = match input.base_mode.as_str() {
        "plan" => BaseMode::Plan,
        _ => BaseMode::Actual,
    };

    let next_visit = match input
        .next_visit
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(s) => Some(parse_date(s, "下次回访时间")?),
        None => None,
    };

    let hp_result = match input
        .hp_result
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some("positive") => Some(crate::store::record::HpResult::Positive),
        Some("negative") => Some(crate::store::record::HpResult::Negative),
        Some(other) => {
            return Err(UseCaseError::new(
                "bad_hp_result",
                format!("未知 Hp 结果：{other}（positive|negative）"),
            ))
        }
        None => None,
    };
    let biopsy_result = input
        .biopsy_result
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());

    let draft = RecordDraft {
        task_uuid: task,
        contact_date: contact,
        channel,
        connect_status: status,
        symptom: input.symptom.clone(),
        adherence: input.adherence.clone(),
        need_revisit: input.need_revisit,
        feedback: input.feedback.clone(),
        hp_tested: input.hp_tested,
        hp_result,
        biopsy_done: input.biopsy_done,
        biopsy_result: biopsy_result.clone(),
        next_visit,
    };
    validate(&draft, today).map_err(|e| UseCaseError::new("invalid_draft", e.to_string()))?;

    let view = TaskRepo::new(db)
        .get(task)
        .map_err(|e| UseCaseError::new("task", format!("{e:?}")))?
        .ok_or_else(|| UseCaseError::new("task", "任务不存在"))?;

    let nodes = TemplateRepo::new(db)
        .nodes(view.template_uuid)
        .map_err(|e| UseCaseError::new("template", format!("{e:?}")))?;
    let next_node = nodes.iter().find(|n| n.seq > view.node_seq).cloned();

    // 下一节点任务若在导入时已预生成，登记只关当前任务，不再新建。
    let next_already_exists = match &next_node {
        Some(n) => db
            .count(
                "SELECT COUNT(*) FROM task WHERE visit_uuid = ? AND template_uuid = ? \
                 AND node_seq = ? AND status = 'pending' AND deleted_at IS NULL",
                &[
                    Value::Text(view.visit_uuid.to_string()),
                    Value::Text(view.template_uuid.to_string()),
                    Value::Int(n.seq as i64),
                ],
            )
            .unwrap_or(0)
            > 0,
        None => false,
    };

    let facts = crate::domain::schedule::TaskFacts {
        base_date: view.base_date,
        offset_days: view.offset_days,
        due_date: view.due_date,
        base_mode: view.base_mode,
        origin: None,
    };

    // 下一节点已预生成的那条 pending 任务：(uuid, due_date, offset_days)
    let existing_next: Option<(Uuid, Date, i32)> = if next_already_exists {
        db.query_one(
            "SELECT uuid, due_date, offset_days FROM task WHERE visit_uuid = ? AND template_uuid = ? \
             AND node_seq = ? AND status = 'pending' AND deleted_at IS NULL LIMIT 1",
            &[
                Value::Text(view.visit_uuid.to_string()),
                Value::Text(view.template_uuid.to_string()),
                Value::Int(next_node.as_ref().map(|n| n.seq).unwrap_or(0) as i64),
            ],
        )
        .ok()
        .flatten()
        .and_then(|r| {
            let uuid = r[0].as_text().and_then(Uuid::parse)?;
            let due = r[1].as_text().and_then(|s| Date::parse(s).ok())?;
            let off = r[2].as_int().unwrap_or(0) as i32;
            Some((uuid, due, off))
        })
    } else {
        None
    };

    // 医生显式填的「下次回访时间」只在「接通且不结束随访」时生效。
    let manual_next = if status.is_connected() && !input.end_after_visit {
        next_visit
    } else {
        None
    };

    let info = if let Some(due) = manual_next {
        Some(crate::domain::followup::NextInfo {
            due_date: due,
            explain: format!("医生指定下次回访：{due}"),
            branch: crate::domain::followup::Branch::Next,
        })
    } else if let Some((_, due, _)) = existing_next {
        Some(crate::domain::followup::NextInfo {
            due_date: due,
            explain: format!("下一节点任务已在生成时建好（{due}），本次只关掉当前任务"),
            branch: crate::domain::followup::Branch::Next,
        })
    } else {
        crate::domain::followup::plan_next(
            &draft,
            facts.due_date,
            next_node.as_ref().map(|n| n.seq).unwrap_or(view.node_seq + 1),
            next_node
                .as_ref()
                .map(|n| n.task_kind.clone())
                .unwrap_or(TaskKind::Symptom),
            next_node.as_ref().map(|n| n.offset_days).unwrap_or(1),
            base_mode,
            input.end_after_visit,
        )
    };

    let next_task: Option<NewTask> = if existing_next.is_some() {
        None
    } else {
        info.as_ref().map(|i| {
            // 显式下次回访时间：offset 重算为「该日期 − 本次回访日」，保住 base + offset = due。
            let manual = manual_next.is_some()
                && i.branch == crate::domain::followup::Branch::Next;
            let offset = if manual {
                i.due_date.days_since(contact) as i32
            } else {
                match i.branch {
                    crate::domain::followup::Branch::Redial => 1,
                    _ => next_node.as_ref().map(|n| n.offset_days).unwrap_or(1),
                }
            };
            NewTask {
                visit_uuid: view.visit_uuid,
                template_uuid: view.template_uuid,
                template_name: view.template_name.clone(),
                node_seq: next_node.as_ref().map(|n| n.seq).unwrap_or(view.node_seq + 1),
                offset_days: offset,
                base_date: i.due_date.add_days(-(offset as i64)),
                base_mode: if manual { BaseMode::Actual } else { base_mode },
                due_date: i.due_date,
                task_kind: next_node
                    .as_ref()
                    .map(|n| n.task_kind.clone())
                    .unwrap_or(TaskKind::Symptom),
                origin: Some(if manual {
                    "manual-next".into()
                } else {
                    match i.branch {
                        crate::domain::followup::Branch::Redial => "redial".into(),
                        _ => "next".into(),
                    }
                }),
            }
        })
    };

    // 下一任务的动作：已预生成 + 显式下次回访 → 改期它；已预生成无显式 → 只关当前；
    // 否则按 next_task 新建。
    let action = match (&existing_next, manual_next) {
        (Some((uuid, _, _)), Some(due)) => crate::store::record::NextAction::Reschedule {
            task_uuid: *uuid,
            new_due: due,
            reason: "医生指定下次回访",
        },
        (Some(_), None) => crate::store::record::NextAction::None,
        (None, _) => match &next_task {
            Some(t) => crate::store::record::NextAction::Create(t),
            None => crate::store::record::NextAction::None,
        },
    };

    let req = RegisterRequest {
        task_uuid: task,
        contact_date: contact,
        channel,
        connect_status: status,
        symptom: if status.is_connected() { input.symptom.clone() } else { None },
        adherence: if status.is_connected() { input.adherence.clone() } else { None },
        need_revisit: if status.is_connected() { input.need_revisit } else { None },
        feedback: if status.is_connected() { input.feedback.clone() } else { None },
        hp_tested: if status.is_connected() { input.hp_tested } else { None },
        hp_result: if status.is_connected() { hp_result } else { None },
        biopsy_done: if status.is_connected() { input.biopsy_done } else { None },
        biopsy_result: if status.is_connected() { biopsy_result } else { None },
    };

    let out = crate::store::record::register_followup_action(
        db,
        &req,
        action,
        crate::store::record::FAULT_NONE,
    )
    .map_err(|e| UseCaseError::new("register", e.to_string()))?;

    Ok(SaveResultDto {
        record_uuid: out.record_uuid.to_string(),
        next_due: info.as_ref().map(|i| i.due_date.to_string()),
        branch: match info.as_ref().map(|i| i.branch) {
            None => "end",
            Some(crate::domain::followup::Branch::Redial) => "redial",
            Some(crate::domain::followup::Branch::End) => "end",
            Some(crate::domain::followup::Branch::Next) => "next",
        }
        .into(),
        explain: info.map(|i| i.explain).unwrap_or_else(|| "结束随访：本链不再生成后继任务".into()),
    })
}

// ---------- 平台录入回访时间（SLICE-FOLLOW-07） ----------

pub struct SetNextVisitInput {
    pub patient_uuid: String,
    pub next_visit: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct SetNextVisitDto {
    pub task_uuid: String,
    pub original_due: String,
    pub due_date: String,
    pub explain: String,
}

/// 平台录入回访时间：把该患者**最早一条待办任务**改期到所选日期。
///
/// 复用 `TaskRepo::reschedule`（重设 `base_date` 保住 `due_date = base_date + offset_days`，
/// 追加 `task_reschedule` 留痕）；不新建任务、不写 record —— 名单缺的是「什么时候回访」，
/// 不是一次已完成的回访。
pub fn set_next_visit(db: &Db, input: &SetNextVisitInput, today: Date) -> UcResult<SetNextVisitDto> {
    let patient = Uuid::parse(&input.patient_uuid)
        .ok_or_else(|| UseCaseError::new("bad_uuid", "患者 id 不是合法 UUID"))?;
    let due = parse_date(&input.next_visit, "下次回访时间")?;
    if due < today {
        return Err(UseCaseError::new(
            "invalid_next_visit",
            format!("下次回访时间 {due} 不能早于今天 {today}"),
        ));
    }
    let repo = TaskRepo::new(db);
    let task = repo
        .earliest_pending_for_patient(patient)
        .map_err(|e| UseCaseError::new("task", format!("{e:?}")))?
        .ok_or_else(|| {
            UseCaseError::new("no_pending_task", "该患者没有待办任务（未生成任务或该链已结束）")
        })?;
    repo.reschedule(task.uuid, due, Some("平台录入回访时间"))
        .map_err(|e| UseCaseError::new("reschedule", format!("{e:?}")))?;
    let new_base = due.add_days(-(task.offset_days as i64));
    Ok(SetNextVisitDto {
        task_uuid: task.uuid.to_string(),
        original_due: task.due_date.to_string(),
        due_date: due.to_string(),
        explain: format!(
            "改期：{} → {}（基准日重设为 {}，间隔 {} 天不变）",
            task.due_date, due, new_base, task.offset_days
        ),
    })
}

// ---------- 报表 ----------

pub fn month_stats_dto(db: &Db, any_day: Date, today: Date) -> UcResult<MonthStatsDto> {
    let s = month_stats(db, any_day, today).map_err(|e| UseCaseError::new("stats", e.to_string()))?;
    let d = distribution(db, any_day).map_err(|e| UseCaseError::new("stats", e.to_string()))?;
    Ok(MonthStatsDto {
        due: s.due,
        visited: s.visited,
        not_visited: s.not_visited,
        lost: s.lost,
        connect_rate: s.connect_rate,
        by_connect: d.by_connect,
        by_template: d.by_template,
        caliber: crate::domain::stats::caliber_text(),
    })
}

pub fn export(
    db: &Db,
    out: &std::path::Path,
    pending: bool,
    format: Format,
    today: Date,
) -> UcResult<usize> {
    if pending {
        export_pending_as(db, &Filter::default(), today, out, format)
            .map_err(|e| UseCaseError::new("export", e.to_string()))
    } else {
        export_records(db, &ExportRequest { filter: Filter::default(), format }, out)
            .map_err(|e| UseCaseError::new("export", e.to_string()))
    }
}

pub fn counts(db: &Db) -> UcResult<CountsDto> {
    let c = all_counts(db).map_err(|e| UseCaseError::new("counts", e.to_string()))?;
    let get = |name: &str| -> i64 {
        c.iter().find(|(t, _)| t == name).map(|(_, n)| *n).unwrap_or(0)
    };
    Ok(CountsDto {
        patient: get("patient"),
        visit: get("visit"),
        template: get("template"),
        template_node: get("template_node"),
        task: get("task"),
        record: get("record"),
        task_reschedule: get("task_reschedule"),
        local_reminder_state: get("local_reminder_state"),
    })
}

// ---------- 保全 ----------

pub fn backup(
    db: &Db,
    db_path: &std::path::Path,
    out: &std::path::Path,
    passphrase: &str,
) -> UcResult<BackupInfoDto> {
    let meta = crate::store::backup::create_backup(db, db_path, out, passphrase)
        .map_err(|e| UseCaseError::new("backup", e.to_string()))?;
    Ok(BackupInfoDto {
        path: out.display().to_string(),
        schema_version: meta.schema_version,
        created_at: meta.created_at,
    })
}

pub fn restore(db_path: &std::path::Path, from: &std::path::Path, passphrase: &str) -> UcResult<i32> {
    let meta = crate::store::backup::restore_backup(db_path, from, passphrase)
        .map_err(|e| UseCaseError::new("restore", e.to_string()))?;
    Ok(meta.schema_version)
}

pub fn clear_all(db: &Db, confirmed: bool) -> UcResult<()> {
    crate::store::backup::clear_all_data(db, confirmed)
        .map_err(|e| UseCaseError::new("clear", e.to_string()))
}

/// 模板列表（界面下拉用）。
pub fn templates(db: &Db) -> UcResult<Vec<(String, String)>> {
    let list = TemplateRepo::new(db)
        .list_active()
        .map_err(|e| UseCaseError::new("template", format!("{e:?}")))?;
    Ok(list.into_iter().map(|t| (t.uuid.to_string(), t.name)).collect())
}

/// 建模板（首次使用或测试夹具用）。
pub fn create_template(db: &Db, name: &str, offsets: &[i32]) -> UcResult<String> {
    let repo = TemplateRepo::new(db);
    let uuid = repo
        .create(name, None)
        .map_err(|e| UseCaseError::new("template", format!("{e:?}")))?;
    for (i, off) in offsets.iter().enumerate() {
        repo.add_node(uuid, (i + 1) as i32, *off, TaskKind::Symptom)
            .map_err(|e| UseCaseError::new("template", format!("{e:?}")))?;
    }
    Ok(uuid.to_string())
}

/// 患者名单的一行（FR-013）：姓名 + 真表的四列（病人号 / 门诊号 / 报告时间 / 报告结论）。
///
/// **不含 phone**：患者名单不显示手机号（手机号只作筛选条件）。
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct SearchRowDto {
    pub patient_uuid: String,
    pub name: String,
    pub patient_no: Option<String>,
    pub outpatient_no: Option<String>,
    pub report_date: Option<String>,
    pub report_conclusion: Option<String>,    /// 该患者最早一条待办任务的 `due_date`（无 pending → null）。检索页「录入回访时间」弹窗回显当前值。
    pub next_due_date: Option<String>,

}

/// 患者与就诊的检索（报表页用）。
pub fn search_patients(db: &Db, filter: &Filter, offset: usize, limit: usize) -> UcResult<Vec<SearchRowDto>> {
    Ok(search_page(db, filter, offset, limit)?.rows)
}

/// 检索的一页：`rows` 是当前页，`total` 是全量计数（与 `rows` 共用 `build_where`）。
#[derive(Serialize, Clone)]
pub struct SearchPageDto {
    pub rows: Vec<SearchRowDto>,
    pub total: usize,
}

/// 服务端分页（FR-013）：`LIMIT/OFFSET` + `COUNT`。打开检索页时以空 `Filter` 调它，
/// 直接得到全部患者名单的第一页。
pub fn search_page(
    db: &Db,
    filter: &Filter,
    offset: usize,
    limit: usize,
) -> UcResult<SearchPageDto> {
    let page = crate::domain::query::search(db, filter, offset, limit)
        .map_err(|e| UseCaseError::new("search", e.to_string()))?;
    Ok(SearchPageDto {
        rows: page
            .rows
            .into_iter()
            .map(|r| SearchRowDto {
                patient_uuid: r.patient_uuid,
                name: r.name,
                patient_no: r.patient_no,
                outpatient_no: r.outpatient_no,
                report_date: r.report_date.map(|d| d.to_string()),
                report_conclusion: r.report_conclusion,                next_due_date: r.next_due_date.map(|d| d.to_string()),

            })
            .collect(),
        total: page.total,
    })
}

/// 供界面显示「今天」：本地日期。
pub fn today() -> Date {
    Date::today_local()
}

// ---------- 患者时间线（FR-012） ----------

#[derive(Serialize, Clone)]
pub struct TimelineEntryDto {
    /// 发生的日期（就诊日 / 到期日 / 回访日）。
    pub at: String,
    /// "visit" | "task" | "record"
    pub kind: String,
    pub visit_uuid: String,
    /// 归属哪条就诊链。同一 visit 的条目共用一个标签，跨链不复用。
    pub chain_label: String,
    pub summary: String,
    pub task_uuid: Option<String>,
    pub status: Option<String>,
    /// 该就诊已作废：仍要显示（病历不断档），但界面标灰。
    pub voided: bool,
}

/// 患者信息模块（FR-012）：真表那一行的五列 —— 病人号 / 门诊号 / 电话号码 / 报告时间 / 报告结论。
///
/// 数据来自 `patient.patient_no` / `patient.phone` 与该患者**最近一次就诊**的
/// `visit.outpatient_no` / `visit.report_date` / `visit.report_conclusion`。
#[derive(Serialize, Clone)]
pub struct PatientInfoDto {
    pub patient_no: Option<String>,
    pub outpatient_no: Option<String>,
    pub phone: Option<String>,
    pub report_date: Option<String>,
    pub report_conclusion: Option<String>,
}

#[derive(Serialize, Clone)]
pub struct TimelineDto {
    pub patient_uuid: String,
    pub patient_name: String,
    /// 患者信息模块（病历上方）。
    pub patient_info: PatientInfoDto,
    pub entries: Vec<TimelineEntryDto>,
    /// 链数。两次就诊 = 两条互不影响的链（FR-002）。
    pub chains: usize,
}

/// 患者时间线：把该患者的**每条就诊链**上的就诊、任务与回访记录合并成一条时间流。
///
/// 关键点：**按 visit 分组而不是拍平**。一个患者两次就诊是两条互不影响的链，
/// 用 patient→record 的两表 JOIN 会把第二次的记录挂到第一次的链上，
/// 医生看到的病历顺序就是错的。
///
/// 作废的就诊**保留**（带 `voided` 标记）：病历不因为「作废」而断档。
pub fn patient_timeline(db: &Db, patient_uuid: &str) -> UcResult<TimelineDto> {
    let uuid = Uuid::parse(patient_uuid)
        .ok_or_else(|| UseCaseError::new("bad_uuid", format!("不是合法 UUID：{patient_uuid}")))?;

    let patient = db
        .query_one(
            "SELECT name, patient_no, phone FROM patient WHERE uuid = ?",
            &[Value::Text(uuid.to_string())],
        )
        .map_err(|e| UseCaseError::new("timeline", e.to_string()))?
        .ok_or_else(|| UseCaseError::new("not_found", "患者不存在"))?;
    let patient_name = patient[0].as_text().unwrap_or("").to_string();
    let patient_no = patient[1].as_text().map(|s| s.to_string());
    let phone = patient[2].as_text().map(|s| s.to_string());

    // 含已作废的：病历不能断档。
    let visits = db
        .query_all(
            "SELECT uuid, visit_date, visit_type, seq_no, diagnosis, \
             CASE WHEN deleted_at IS NULL THEN 0 ELSE 1 END, \
             outpatient_no, report_date, report_conclusion \
             FROM visit WHERE patient_uuid = ? ORDER BY visit_date, seq_no",
            &[Value::Text(uuid.to_string())],
        )
        .map_err(|e| UseCaseError::new("timeline", e.to_string()))?;

    let mut entries: Vec<TimelineEntryDto> = Vec::new();
    let mut chains = 0usize;

    for (idx, v) in visits.iter().enumerate() {
        let visit_uuid = v[0].as_text().unwrap_or("").to_string();
        let visit_date = v[1].as_text().unwrap_or("").to_string();
        let visit_type = v[2].as_text().unwrap_or("").to_string();
        let seq_no = v[3].as_int().unwrap_or(1);
        let diagnosis = v[4].as_text().map(|s| s.to_string());
        let voided = v[5].as_int().unwrap_or(0) != 0;
        chains += 1;

        let ordinal = if idx == 0 { "首次就诊".to_string() } else { format!("第 {} 次就诊", idx + 1) };
        let seq_suffix = if seq_no > 1 { format!("（同日第 {seq_no} 次）") } else { String::new() };
        let chain_label = format!("{visit_date} {visit_type} · {ordinal}{seq_suffix}");

        let mut summary = format!("{visit_type}{seq_suffix}");
        if let Some(d) = &diagnosis {
            if !d.is_empty() {
                summary.push_str(&format!("：{d}"));
            }
        }
        if voided {
            summary.push_str("（已作废）");
        }

        entries.push(TimelineEntryDto {
            at: visit_date.clone(),
            kind: "visit".into(),
            visit_uuid: visit_uuid.clone(),
            chain_label: chain_label.clone(),
            summary,
            task_uuid: None,
            status: None,
            voided,
        });

        // 该链下的任务与回访记录
        let tasks = db
            .query_all(
                "SELECT t.uuid, t.due_date, t.template_name, t.node_seq, t.status, t.task_kind \
                 FROM task t WHERE t.visit_uuid = ? AND t.deleted_at IS NULL \
                 ORDER BY t.node_seq",
                &[Value::Text(visit_uuid.clone())],
            )
            .map_err(|e| UseCaseError::new("timeline", e.to_string()))?;

        for t in tasks {
            let task_uuid = t[0].as_text().unwrap_or("").to_string();
            let due = t[1].as_text().unwrap_or("").to_string();
            let template_name = t[2].as_text().unwrap_or("").to_string();
            let node_seq = t[3].as_int().unwrap_or(0);
            let status = t[4].as_text().unwrap_or("").to_string();
            let kind = t[5].as_text().unwrap_or("").to_string();

            entries.push(TimelineEntryDto {
                at: due.clone(),
                kind: "task".into(),
                visit_uuid: visit_uuid.clone(),
                chain_label: chain_label.clone(),
                summary: format!(
                    "应访 · {template_name} 第 {node_seq} 次（{}）",
                    match kind.as_str() {
                        "symptom" => "症状随访",
                        "recheck" => "复查提醒",
                        "revisit" => "复诊提醒",
                        _ => "随访",
                    }
                ),
                task_uuid: Some(task_uuid.clone()),
                status: Some(status.clone()),
                voided,
            });

            let rec = db
                .query_one(
                    "SELECT contact_date, connect_status, channel, feedback, symptom, \
                     hp_tested, hp_result, biopsy_done, biopsy_result \
                     FROM record WHERE task_uuid = ? AND deleted_at IS NULL",
                    &[Value::Text(task_uuid)],
                )
                .map_err(|e| UseCaseError::new("timeline", e.to_string()))?;

            if let Some(r) = rec {
                let contact = r[0].as_text().unwrap_or("").to_string();
                let connect = r[1].as_text().unwrap_or("").to_string();
                let channel = r[2].as_text().unwrap_or("").to_string();
                let feedback = r[3].as_text().unwrap_or("").to_string();
                let symptom = r[4].as_text().unwrap_or("").to_string();
                let hp_tested = r[5].as_int();
                let hp_result = r[6].as_text().unwrap_or("").to_string();
                let biopsy_done = r[7].as_int();
                let biopsy_result = r[8].as_text().unwrap_or("").to_string();
                let mut s = format!(
                    "回访 · {} · {}",
                    match channel.as_str() {
                        "phone" => "电话",
                        "sms" => "短信",
                        "wechat" => "微信",
                        "visit" => "来诊",
                        _ => "其他",
                    },
                    match connect.as_str() {
                        "connected" => "接通",
                        "unreachable" => "未接通",
                        "wrong_number" => "号码错误",
                        "refused" => "拒访",
                        _ => "未知",
                    }
                );
                if !symptom.is_empty() {
                    s.push_str(&format!("｜{symptom}"));
                }
                match hp_tested {
                    Some(1) => {
                        let tag = match hp_result.as_str() {
                            "positive" => "阳性",
                            "negative" => "阴性",
                            "" => "",
                            other => other,
                        };
                        if tag.is_empty() {
                            s.push_str("｜查Hp：是");
                        } else {
                            s.push_str(&format!("｜查Hp：是（{tag}）"));
                        }
                    }
                    Some(0) => s.push_str("｜查Hp：否"),
                    _ => {}
                }
                match biopsy_done {
                    Some(1) => {
                        if biopsy_result.is_empty() {
                            s.push_str("｜病检：是");
                        } else {
                            s.push_str(&format!("｜病检：是（{biopsy_result}）"));
                        }
                    }
                    Some(0) => s.push_str("｜病检：否"),
                    _ => {}
                }
                if !feedback.is_empty() {
                    s.push_str(&format!("｜{feedback}"));
                }
                entries.push(TimelineEntryDto {
                    at: contact,
                    kind: "record".into(),
                    visit_uuid: visit_uuid.clone(),
                    chain_label: chain_label.clone(),
                    summary: s,
                    task_uuid: None,
                    status: Some(connect),
                    voided,
                });
            }
        }
    }

    // 最近的在最上；同一天内按 visit → task → record 的稳定次序。
    let rank = |k: &str| match k {
        "visit" => 0,
        "task" => 1,
        _ => 2,
    };
    entries.sort_by(|a, b| {
        b.at
            .cmp(&a.at)
            .then_with(|| rank(&a.kind).cmp(&rank(&b.kind)))
            .then_with(|| a.chain_label.cmp(&b.chain_label))
    });

    // 患者信息取**最近一次就诊**的那份报告（visits 按 visit_date, seq_no 升序，取最后一条）。
    let latest = visits.last();
    let patient_info = PatientInfoDto {
        patient_no,
        outpatient_no: latest.and_then(|v| v[6].as_text().map(|s| s.to_string())),
        phone,
        report_date: latest.and_then(|v| v[7].as_text().map(|s| s.to_string())),
        report_conclusion: latest.and_then(|v| v[8].as_text().map(|s| s.to_string())),
    };

    Ok(TimelineDto {
        patient_uuid: uuid.to_string(),
        patient_name,
        patient_info,
        entries,
        chains,
    })
}


#[allow(dead_code)]
fn _keep_imports(_: MergePolicy) {}
