//! 冲突决策、单事务提交、错误回执。
//!
//! 对应 `SLICE-IMPORT-04/05/06`。三种情形必须分开：
//! * **行级校验失败** → 该行进回执，其余行照常入库，批次提交（FR-005）；
//! * **写入期约束冲突** → `ROLLBACK TO SAVEPOINT` 只回该行，其余继续；
//! * **基础设施失败** → 整批回滚，重启后无半条（NFR-002）。

use crate::domain::import::validate::{ConflictKind, Triage, ValidRow};
use crate::store::patient::{MergePolicy, PatientRepo};
use crate::store::sqlite::{Db, Value};
use crate::store::task::NewTask;
use crate::store::visit::VisitRepo;
use crate::uuid::Uuid;

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum ConflictDecision {
    Skip,
    Overwrite,
    CreateNew,
}

#[derive(Clone, Debug, Default)]
pub struct Confirmations {
    pub by_line: std::collections::HashMap<usize, ConflictDecision>,
    /// 全局「覆盖更新」开关，默认关；只对 `FieldMismatch` 生效。
    pub global_overwrite: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Resolved {
    pub to_write: Vec<(ValidRow, ConflictDecision)>,
    pub skipped: Vec<usize>,
    /// 还没决策的冲突行 —— 非空时提交入口必须拒绝执行。
    pub pending: Vec<usize>,
}

/// 把冲突行按决策分配到「写 / 跳过 / 待决」。
pub fn resolve(triage: &Triage, c: &Confirmations) -> Resolved {
    let mut out = Resolved::default();
    let conflicted: std::collections::HashMap<usize, ConflictKind> =
        triage.conflicts.iter().map(|x| (x.line, x.kind)).collect();

    for row in &triage.valid {
        match conflicted.get(&row.line) {
            None => out.to_write.push((row.clone(), ConflictDecision::CreateNew)),
            Some(kind) => {
                let decision = c.by_line.get(&row.line).copied().or_else(|| {
                    if c.global_overwrite && *kind == ConflictKind::FieldMismatch {
                        Some(ConflictDecision::Overwrite)
                    } else {
                        None
                    }
                });
                match decision {
                    None => out.pending.push(row.line),
                    Some(ConflictDecision::Skip) => out.skipped.push(row.line),
                    Some(d) => out.to_write.push((row.clone(), d)),
                }
            }
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceiptLine {
    /// 原始 Excel 行号，1 基。
    pub excel_line: usize,
    pub column: Option<String>,
    pub raw_value: String,
    pub reason: String,
}

#[derive(Clone, Debug)]
pub struct Receipt {
    pub import_id: Uuid,
    pub total: usize,
    pub written: usize,
    pub lines: Vec<ReceiptLine>,
}

#[derive(Debug)]
pub enum CommitError {
    /// 还有未决策的冲突行：不得提交。
    PendingConflicts(Vec<usize>),
    Db(crate::store::sqlite::DbError),
    Record(crate::store::record::RecordError),
    /// 该行填了「回访时间 / 回访反馈」，但没有可挂的回访任务（缺模板名 → 没生成任务）。
    FollowupWithoutTask,
    Patient(crate::store::patient::PatientError),
    Visit(crate::store::visit::VisitError),
    Task(crate::store::task::TaskError),
    EmptySheet,
}

impl std::fmt::Display for CommitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CommitError::PendingConflicts(lines) => write!(
                f,
                "还有 {} 条冲突未决策（第 {:?} 行）：必须逐条选择跳过/覆盖/另建，不能默认处理",
                lines.len(),
                lines
            ),
            CommitError::Db(e) => write!(f, "{e}"),
            CommitError::Patient(e) => write!(f, "{e}"),
            CommitError::Visit(e) => write!(f, "{e}"),
            CommitError::Task(e) => write!(f, "{e}"),
            CommitError::Record(e) => write!(f, "{e}"),
            CommitError::FollowupWithoutTask => write!(
                f,
                "该行填了「回访时间 / 回访反馈」，但没有可挂的回访任务（缺「回访模板名」列，导入时也没选默认模板）"
            ),
            CommitError::EmptySheet => write!(f, "文件里没有数据行"),
        }
    }
}

impl std::error::Error for CommitError {}

impl From<crate::store::sqlite::DbError> for CommitError {
    fn from(e: crate::store::sqlite::DbError) -> Self {
        CommitError::Db(e)
    }
}
impl From<crate::store::patient::PatientError> for CommitError {
    fn from(e: crate::store::patient::PatientError) -> Self {
        CommitError::Patient(e)
    }
}
impl From<crate::store::visit::VisitError> for CommitError {
    fn from(e: crate::store::visit::VisitError) -> Self {
        CommitError::Visit(e)
    }
}
impl From<crate::store::task::TaskError> for CommitError {
    fn from(e: crate::store::task::TaskError) -> Self {
        CommitError::Task(e)
    }
}
impl From<crate::store::record::RecordError> for CommitError {
    fn from(e: crate::store::record::RecordError) -> Self {
        CommitError::Record(e)
    }
}

/// 由调用方提供「这一步要生成哪些任务」，把 M-SCHEDULE 的判断留在领域层。
pub trait TaskPlanner {
    fn plan(&self, visit_uuid: Uuid, template_name: &str) -> Result<Vec<NewTask>, String>;
}

/// 空 planner：只导患者与就诊，不生成任务。
pub struct NoTasks;
impl TaskPlanner for NoTasks {
    fn plan(&self, _: Uuid, _: &str) -> Result<Vec<NewTask>, String> {
        Ok(Vec::new())
    }
}

#[derive(Debug)]
pub struct CommitOutcome {
    pub receipt: Receipt,
    pub visits: Vec<Uuid>,
}

/// 提交。合法行（含已决策的冲突行）**只走一次事务**。
pub fn commit(
    db: &Db,
    resolved: &Resolved,
    triage_total: usize,
    planner: &dyn TaskPlanner,
) -> Result<CommitOutcome, CommitError> {
    if !resolved.pending.is_empty() {
        return Err(CommitError::PendingConflicts(resolved.pending.clone()));
    }
    if triage_total == 0 {
        return Err(CommitError::EmptySheet);
    }

    let patients = PatientRepo::new(db);
    let visits = VisitRepo::new(db);
    let import_id = Uuid::new_v4();
    let mut receipt = Receipt {
        import_id,
        total: triage_total,
        written: 0,
        lines: Vec::new(),
    };
    let mut created_visits = Vec::new();

    db.exec_batch("BEGIN IMMEDIATE;")?;
    let body = (|| -> Result<(), CommitError> {
        for (idx, (row, decision)) in resolved.to_write.iter().enumerate() {
            // 行级 savepoint：写入期撞约束只废这一行，不拖累整批。
            let sp = format!("row_{idx}");
            db.exec_batch(&format!("SAVEPOINT {sp};"))?;
            let row_result = (|| -> Result<Uuid, CommitError> {
                let policy = match decision {
                    ConflictDecision::Overwrite => MergePolicy::Overwrite,
                    _ => MergePolicy::Skip,
                };
                let outcome = patients.upsert(&row.patient, policy)?;
                let patient_uuid = outcome.uuid();

                let (date, kind) = (row.visit.visit_date, row.visit.visit_type.clone());
                let seq = match decision {
                    ConflictDecision::CreateNew => {
                        if visits.max_seq_no(patient_uuid, date, &kind)? > 0 {
                            visits.max_seq_no(patient_uuid, date, &kind)? + 1
                        } else {
                            1
                        }
                    }
                    // 覆盖更新：复用既有那条就诊，不新增
                    _ => 1,
                };
                let mut v = row.visit.clone();
                v.patient_uuid = patient_uuid;
                let visit_uuid = visits.insert(&v, seq)?;

                let mut task_uuids: Vec<Uuid> = Vec::new();
                if !row.template_name.is_empty() {
                    let tasks = planner
                        .plan(visit_uuid, &row.template_name)
                        .map_err(|e| CommitError::Task(crate::store::task::TaskError::Db(
                            crate::store::sqlite::DbError { code: -1, msg: e, sql: None },
                        )))?;
                    if !tasks.is_empty() {
                        task_uuids = crate::store::task::TaskRepo::new(db).insert_many(&tasks)?;
                    }
                }

                // 真表里「回访时间 / 回访反馈」两列有值 → 这份报告的回访已登记过。
                // 挂在第一节点任务上并把它置完成。
                if let Some(fu) = &row.followup {
                    match task_uuids.first() {
                        Some(task_uuid) => {
                            let req = crate::store::record::RegisterRequest {
                                task_uuid: *task_uuid,
                                contact_date: fu.contact_date,
                                channel: crate::store::record::Channel::Phone,
                                connect_status: crate::store::record::ConnectStatus::Connected,
                                symptom: None,
                                adherence: None,
                                need_revisit: None,
                                feedback: Some(fu.feedback.clone()),
                                hp_tested: None,
                                hp_result: None,
                                biopsy_done: None,
                                biopsy_result: None,
                            };
                            crate::store::record::register_followup(db, &req, None)
                                .map_err(CommitError::Record)?;
                        }
                        None => {
                            // 没有任务可挂：回访数据无处存 —— 显式失败，不静默丢。
                            return Err(CommitError::FollowupWithoutTask);
                        }
                    }
                }
                Ok(visit_uuid)
            })();

            match row_result {
                Ok(visit_uuid) => {
                    db.exec_batch(&format!("RELEASE {sp};"))?;
                    created_visits.push(visit_uuid);
                    receipt.written += 1;
                }
                Err(e) => {
                    db.exec_batch(&format!("ROLLBACK TO {sp};"))?;
                    db.exec_batch(&format!("RELEASE {sp};"))?;
                    receipt.lines.push(ReceiptLine {
                        excel_line: row.line,
                        column: None,
                        raw_value: row.patient.name.clone(),
                        reason: e.to_string(),
                    });
                }
            }
        }
        Ok(())
    })();

    match body {
        Ok(()) => {
            db.exec_batch("COMMIT;")?;
            Ok(CommitOutcome { receipt, visits: created_visits })
        }
        Err(e) => {
            let _ = db.exec_batch("ROLLBACK;");
            Err(e)
        }
    }
}

/// CSV 回执：UTF-8 BOM + CRLF，含逗号/引号/换行的字段双引号包裹。
pub fn to_csv(r: &Receipt) -> Vec<u8> {
    let mut s = String::new();
    s.push_str("行号,列名,原始值,原因\r\n");
    for l in &r.lines {
        s.push_str(&format!(
            "{},{},{},{}\r\n",
            l.excel_line,
            csv_field(l.column.as_deref().unwrap_or("")),
            csv_field(&l.raw_value),
            csv_field(&l.reason)
        ));
    }
    let mut out = vec![0xEF, 0xBB, 0xBF];
    out.extend_from_slice(s.as_bytes());
    out
}

fn csv_field(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

#[allow(dead_code)]
fn _unused(v: Value) -> Value {
    v
}
