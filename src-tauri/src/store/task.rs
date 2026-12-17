//! task repository：生成、按状态+到期日查询、状态变更。
//!
//! 对应 `SLICE-STORE-03`。`due_on` 与 `overdue` 用 `=` 与 `<` 划分，
//! 交集必然为空 —— 这是架构不变量 4（今日与逾期不相交）的结构性保证，
//! 不靠调用方去重。

use crate::date::Date;
use crate::store::guard::where_live;
use crate::store::sqlite::{Db, DbError, Value};
use crate::store::template::TaskKind;
use crate::uuid::Uuid;

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum TaskStatus {
    Pending,
    Done,
    Skipped,
    Cancelled,
}

impl TaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            TaskStatus::Pending => "pending",
            TaskStatus::Done => "done",
            TaskStatus::Skipped => "skipped",
            TaskStatus::Cancelled => "cancelled",
        }
    }
    pub fn parse(s: &str) -> Option<TaskStatus> {
        match s {
            "pending" => Some(TaskStatus::Pending),
            "done" => Some(TaskStatus::Done),
            "skipped" => Some(TaskStatus::Skipped),
            "cancelled" => Some(TaskStatus::Cancelled),
            _ => None,
        }
    }
}

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum BaseMode {
    /// 按计划：基准 = 上次应访日。
    Plan,
    /// 按实际：基准 = 本次实际回访日。
    Actual,
}

impl BaseMode {
    pub fn as_str(self) -> &'static str {
        match self {
            BaseMode::Plan => "plan",
            BaseMode::Actual => "actual",
        }
    }
    pub fn parse(s: &str) -> Option<BaseMode> {
        match s {
            "plan" => Some(BaseMode::Plan),
            "actual" => Some(BaseMode::Actual),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct NewTask {
    pub visit_uuid: Uuid,
    pub template_uuid: Uuid,
    pub template_name: String,
    pub node_seq: i32,
    pub offset_days: i32,
    pub base_date: Date,
    pub base_mode: BaseMode,
    pub due_date: Date,
    pub task_kind: TaskKind,
    pub origin: Option<String>,
}

#[derive(Clone, Debug)]
pub struct TaskView {
    pub uuid: Uuid,
    pub visit_uuid: Uuid,
    pub template_uuid: Uuid,
    pub patient_uuid: Uuid,
    pub patient_name: String,
    // v2：真表的四列
    pub patient_no: Option<String>,
    pub outpatient_no: Option<String>,
    pub report_date: Option<Date>,
    pub report_conclusion: Option<String>,
    pub phone: Option<String>,
    pub visit_date: Date,
    pub due_date: Date,
    pub base_date: Date,
    pub offset_days: i32,
    pub base_mode: BaseMode,
    pub template_name: String,
    pub node_seq: i32,
    pub task_kind: TaskKind,
    pub status: TaskStatus,
}

#[derive(Debug)]
pub enum TaskError {
    Db(DbError),
    Duplicate { node_seq: i32 },
    NotFound,
    NotPending,
}

impl std::fmt::Display for TaskError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TaskError::Db(e) => write!(f, "{e}"),
            TaskError::Duplicate { node_seq } => {
                write!(f, "同一就诊已存在该模板的节点 {node_seq} 的任务")
            }
            TaskError::NotFound => write!(f, "任务不存在"),
            TaskError::NotPending => write!(f, "任务不是待办状态，无法登记"),
        }
    }
}

impl std::error::Error for TaskError {}

impl From<DbError> for TaskError {
    fn from(e: DbError) -> Self {
        TaskError::Db(e)
    }
}

fn now_iso() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs().to_string())
        .unwrap_or_else(|_| "0".into())
}

const VIEW_SELECT: &str = "SELECT t.uuid, t.visit_uuid, t.template_uuid, v.patient_uuid, p.name, p.phone, \
     v.visit_date, t.due_date, t.base_date, t.offset_days, t.base_mode, \
     t.template_name, t.node_seq, t.task_kind, t.status, \
     p.patient_no, v.outpatient_no, v.report_date, v.report_conclusion \
     FROM task t JOIN visit v ON v.uuid = t.visit_uuid \
     JOIN patient p ON p.uuid = v.patient_uuid";

pub struct TaskRepo<'a> {
    db: &'a Db,
}

impl<'a> TaskRepo<'a> {
    pub fn new(db: &'a Db) -> Self {
        TaskRepo { db }
    }

    /// 批量生成。任一条撞唯一索引 → 整批回滚。
    pub fn insert_many(&self, tasks: &[NewTask]) -> Result<Vec<Uuid>, TaskError> {
        if tasks.is_empty() {
            return Ok(Vec::new());
        }
        self.db.exec_batch("SAVEPOINT tx_insert_many;")?;
        let mut out = Vec::with_capacity(tasks.len());
        for t in tasks {
            let uuid = Uuid::new_v4();
            let res = self.db.execute(
                "INSERT INTO task(uuid, visit_uuid, template_uuid, template_name, node_seq, \
                 offset_days, base_date, base_mode, due_date, task_kind, status, origin, updated_at) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'pending', ?, ?)",
                &[
                    Value::Text(uuid.to_string()),
                    Value::Text(t.visit_uuid.to_string()),
                    Value::Text(t.template_uuid.to_string()),
                    Value::Text(t.template_name.clone()),
                    Value::Int(t.node_seq as i64),
                    Value::Int(t.offset_days as i64),
                    Value::Text(t.base_date.to_string()),
                    Value::Text(t.base_mode.as_str().to_string()),
                    Value::Text(t.due_date.to_string()),
                    Value::Text(t.task_kind.as_str().to_string()),
                    match &t.origin {
                        Some(o) => Value::Text(o.clone()),
                        None => Value::Null,
                    },
                    Value::Text(now_iso()),
                ],
            );
            match res {
                Ok(_) => out.push(uuid),
                Err(e) if e.is_unique_violation() => {
                    let _ = self.db.exec_batch("ROLLBACK;");
                    return Err(TaskError::Duplicate { node_seq: t.node_seq });
                }
                Err(e) => {
                    let _ = self.db.exec_batch("ROLLBACK;");
                    return Err(TaskError::Db(e));
                }
            }
        }
        self.db.exec_batch("RELEASE tx_insert_many;")?;
        Ok(out)
    }

    /// 今日待办：`due_date = today`。
    pub fn due_on(&self, date: Date) -> Result<Vec<TaskView>, TaskError> {
        self.view(
            "t.status = 'pending' AND t.due_date = ? AND t.deleted_at IS NULL",
            &[Value::Text(date.to_string())],
        )
    }

    /// 逾期待办：`due_date < today`。与 `due_on` 用 `=` / `<` 划分，交集为空。
    pub fn overdue(&self, today: Date) -> Result<Vec<TaskView>, TaskError> {
        self.view(
            "t.status = 'pending' AND t.due_date < ? AND t.deleted_at IS NULL",
            &[Value::Text(today.to_string())],
        )
    }

    /// 回访队列：全部 pending 按 `due_date` 升序（含 7 天以外的未来任务）。
    /// 登记时填的「下次回访时间」就排在这里。
    pub fn queue(&self) -> Result<Vec<TaskView>, TaskError> {
        self.view("t.status = 'pending' AND t.deleted_at IS NULL", &[])
    }

    /// 未来 N 天：`today < due_date <= today + n`。
    pub fn upcoming(&self, today: Date, horizon_days: u32) -> Result<Vec<TaskView>, TaskError> {
        let until = today.add_days(horizon_days as i64);
        self.view(
            "t.status = 'pending' AND t.due_date > ? AND t.due_date <= ? AND t.deleted_at IS NULL",
            &[Value::Text(today.to_string()), Value::Text(until.to_string())],
        )
    }

    /// 该患者**最早一条待办任务**：`due_date` 升序，同日按 `node_seq` 升序。
    /// 平台「录入回访时间」改期的就是它；`visit` 已作废的任务不算（INV-2 的同一过滤）。
    pub fn earliest_pending_for_patient(
        &self,
        patient_uuid: Uuid,
    ) -> Result<Option<TaskView>, TaskError> {
        let sql = format!(
            "{VIEW_SELECT} WHERE v.patient_uuid = ? AND t.status = 'pending' \
             AND t.deleted_at IS NULL AND v.deleted_at IS NULL \
             ORDER BY t.due_date ASC, t.node_seq ASC, t.uuid ASC LIMIT 1"
        );
        Ok(self
            .db
            .query_one(&sql, &[Value::Text(patient_uuid.to_string())])?
            .map(row_to_view))
    }

    fn view(&self, predicate: &str, params: &[Value]) -> Result<Vec<TaskView>, TaskError> {
        let sql = format!("{VIEW_SELECT} WHERE {predicate} ORDER BY t.due_date, t.template_name, t.node_seq");
        Ok(self
            .db
            .query_all(&sql, params)?
            .into_iter()
            .map(row_to_view)
            .collect())
    }

    pub fn get(&self, uuid: Uuid) -> Result<Option<TaskView>, TaskError> {
        let sql = format!("{VIEW_SELECT} WHERE t.uuid = ? AND t.deleted_at IS NULL");
        Ok(self
            .db
            .query_one(&sql, &[Value::Text(uuid.to_string())])?
            .map(row_to_view))
    }

    pub fn set_status(&self, uuid: Uuid, status: TaskStatus) -> Result<(), TaskError> {
        let n = self.db.execute(
            "UPDATE task SET status = ?, updated_at = ? WHERE uuid = ? AND deleted_at IS NULL",
            &[
                Value::Text(status.as_str().to_string()),
                Value::Text(now_iso()),
                Value::Text(uuid.to_string()),
            ],
        )?;
        if n == 0 {
            return Err(TaskError::NotFound);
        }
        Ok(())
    }

    /// 改期：重设 `base_date` 以保住 `due_date = base_date + offset_days`（架构不变量 1），
    /// 并追加一条 `task_reschedule` 留痕。**不动 `offset_days`**。
    pub fn reschedule(
        &self,
        uuid: Uuid,
        new_due: Date,
        reason: Option<&str>,
    ) -> Result<(), TaskError> {
        let task = self.get(uuid)?.ok_or(TaskError::NotFound)?;
        let new_base = new_due.add_days(-(task.offset_days as i64));
        let now = now_iso();
        self.db.exec_batch("SAVEPOINT tx_reschedule;")?;
        let res = (|| -> Result<(), TaskError> {
            self.db.execute(
                "UPDATE task SET base_date = ?, due_date = ?, updated_at = ? \
                 WHERE uuid = ? AND deleted_at IS NULL",
                &[
                    Value::Text(new_base.to_string()),
                    Value::Text(new_due.to_string()),
                    Value::Text(now.clone()),
                    Value::Text(uuid.to_string()),
                ],
            )?;
            self.db.execute(
                "INSERT INTO task_reschedule(uuid, task_uuid, original_date, new_date, changed_at, reason, updated_at) \
                 VALUES (?, ?, ?, ?, ?, ?, ?)",
                &[
                    Value::Text(Uuid::new_v4().to_string()),
                    Value::Text(uuid.to_string()),
                    Value::Text(task.due_date.to_string()),
                    Value::Text(new_due.to_string()),
                    Value::Text(now.clone()),
                    match reason {
                        Some(r) => Value::Text(r.to_string()),
                        None => Value::Null,
                    },
                    Value::Text(now),
                ],
            )?;
            Ok(())
        })();
        match res {
            Ok(()) => {
                self.db.exec_batch("RELEASE tx_reschedule;")?;
                Ok(())
            }
            Err(e) => {
                let _ = self.db.exec_batch("ROLLBACK;");
                Err(e)
            }
        }
    }

    /// 该任务的改期历史条数（推导链导出的断言入口）。
    pub fn reschedule_count(&self, uuid: Uuid) -> Result<i64, TaskError> {
        Ok(self.db.count(
            &format!("SELECT COUNT(*) FROM task_reschedule {}", where_live("task_uuid = ?")),
            &[Value::Text(uuid.to_string())],
        )?)
    }
}

fn opt_text(v: Option<&str>) -> Value {
    match v {
        Some(s) if !s.is_empty() => Value::Text(s.to_string()),
        _ => Value::Null,
    }
}

fn row_to_view(r: Vec<Value>) -> TaskView {
    TaskView {
        uuid: r[0].as_text().and_then(Uuid::parse).expect("task.uuid"),
        visit_uuid: r[1].as_text().and_then(Uuid::parse).expect("visit_uuid"),
        template_uuid: r[2].as_text().and_then(Uuid::parse).expect("template_uuid"),
        patient_uuid: r[3].as_text().and_then(Uuid::parse).expect("patient_uuid"),
        patient_name: r[4].as_text().unwrap_or("").to_string(),
        phone: r[5].as_text().map(|s| s.to_string()),
        visit_date: r[6].as_text().and_then(|s| Date::parse(s).ok()).expect("visit_date"),
        due_date: r[7].as_text().and_then(|s| Date::parse(s).ok()).expect("due_date"),
        base_date: r[8].as_text().and_then(|s| Date::parse(s).ok()).expect("base_date"),
        offset_days: r[9].as_int().unwrap_or(0) as i32,
        base_mode: r[10].as_text().and_then(BaseMode::parse).unwrap_or(BaseMode::Actual),
        template_name: r[11].as_text().unwrap_or("").to_string(),
        node_seq: r[12].as_int().unwrap_or(0) as i32,
        task_kind: r[13].as_text().and_then(TaskKind::parse).unwrap_or(TaskKind::Symptom),
        status: r[14].as_text().and_then(TaskStatus::parse).unwrap_or(TaskStatus::Pending),
        patient_no: r[15].as_text().map(|s| s.to_string()),
        outpatient_no: r[16].as_text().map(|s| s.to_string()),
        report_date: r[17].as_text().and_then(|s| Date::parse(s).ok()),
        report_conclusion: r[18].as_text().map(|s| s.to_string()),
    }
}

#[allow(dead_code)]
fn _unused(v: Option<&str>) -> Value {
    opt_text(v)
}
