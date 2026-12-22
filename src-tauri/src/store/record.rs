//! record repository + 回访登记的单事务编排。
//!
//! 对应 `SLICE-STORE-04`。事务边界**只在这里**：领域层（M-FOLLOWUP）只做分派，
//! 不持有连接；它拿到的是「一次调用」，原子性由本函数独占。

use crate::date::Date;
use crate::store::sqlite::{Db, DbError, Value};
use crate::store::task::NewTask;
use crate::store::template::TaskKind;
use crate::uuid::Uuid;

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum ConnectStatus {
    Connected,
    Unreachable,
    WrongNumber,
    Refused,
}

impl ConnectStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ConnectStatus::Connected => "connected",
            ConnectStatus::Unreachable => "unreachable",
            ConnectStatus::WrongNumber => "wrong_number",
            ConnectStatus::Refused => "refused",
        }
    }
    pub fn parse(s: &str) -> Option<ConnectStatus> {
        match s {
            "connected" => Some(ConnectStatus::Connected),
            "unreachable" => Some(ConnectStatus::Unreachable),
            "wrong_number" => Some(ConnectStatus::WrongNumber),
            "refused" => Some(ConnectStatus::Refused),
            _ => None,
        }
    }
    pub fn is_connected(self) -> bool {
        self == ConnectStatus::Connected
    }
}

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum Channel {
    Phone,
    Sms,
    WeChat,
    Visit,
}

impl Channel {
    pub fn as_str(self) -> &'static str {
        match self {
            Channel::Phone => "phone",
            Channel::Sms => "sms",
            Channel::WeChat => "wechat",
            Channel::Visit => "visit",
        }
    }
    pub fn parse(s: &str) -> Option<Channel> {
        match s {
            "phone" => Some(Channel::Phone),
            "sms" => Some(Channel::Sms),
            "wechat" => Some(Channel::WeChat),
            "visit" => Some(Channel::Visit),
            _ => None,
        }
    }
}

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum HpResult {
    Positive,
    Negative,
}

impl HpResult {
    pub fn as_str(self) -> &'static str {
        match self {
            HpResult::Positive => "positive",
            HpResult::Negative => "negative",
        }
    }
    pub fn parse(s: &str) -> Option<HpResult> {
        match s {
            "positive" => Some(HpResult::Positive),
            "negative" => Some(HpResult::Negative),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct RegisterRequest {
    pub task_uuid: Uuid,
    pub contact_date: Date,
    pub channel: Channel,
    pub connect_status: ConnectStatus,
    pub symptom: Option<String>,
    pub adherence: Option<String>,
    pub need_revisit: Option<bool>,
    pub feedback: Option<String>,
    /// 是否查 Hp（NULL / 1 是 / 0 否）
    pub hp_tested: Option<bool>,
    /// 仅 hp_tested = Some(true) 时非空
    pub hp_result: Option<HpResult>,
    /// 是否病检（NULL / 1 是 / 0 否）
    pub biopsy_done: Option<bool>,
    /// 仅 biopsy_done = Some(true) 时非空
    pub biopsy_result: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegisterOutcome {
    pub record_uuid: Uuid,
    pub next_task_uuid: Option<Uuid>,
}

/// 登记时对「下一任务」要做什么。
pub enum NextAction<'a> {
    /// 不生成后继（结束随访）
    None,
    /// 新建一条任务
    Create(&'a NewTask),
    /// 下一节点已预生成：改期它（重设 base_date 以保住等式），并追加 task_reschedule 留痕
    Reschedule { task_uuid: Uuid, new_due: Date, reason: &'a str },
}

#[derive(Debug)]
pub enum RecordError {
    Db(DbError),
    TaskNotPending,
    /// 非接通状态却带了临床字段 —— 拒绝而不是静默丢弃。
    ClinicalFieldsNotApplicable,
}

impl std::fmt::Display for RecordError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RecordError::Db(e) => write!(f, "{e}"),
            RecordError::TaskNotPending => {
                write!(f, "该任务不是待办状态（可能已被登记或已结束随访）")
            }
            RecordError::ClinicalFieldsNotApplicable => write!(
                f,
                "未接通/号码错误/拒访不应带临床字段：这些字段会让失访率统计失真"
            ),
        }
    }
}

impl std::error::Error for RecordError {}

impl From<DbError> for RecordError {
    fn from(e: DbError) -> Self {
        RecordError::Db(e)
    }
}

/// 故障注入点（仅测试使用）：1 = 写完 record 后失败，2 = 关旧任务后失败，
/// 3 = 写下一任务后失败。用于证明「失败时六表计数不变」不是空话。
pub const FAULT_NONE: Option<u8> = None;

fn now_iso() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs().to_string())
        .unwrap_or_else(|_| "0".into())
}

/// 回访登记。三步要么全成、要么全不成（架构不变量 5）。
pub fn register_followup(
    db: &Db,
    req: &RegisterRequest,
    next_task: Option<&NewTask>,
) -> Result<RegisterOutcome, RecordError> {
    register_followup_with_fault(db, req, next_task, FAULT_NONE)
}

pub fn register_followup_with_fault(
    db: &Db,
    req: &RegisterRequest,
    next_task: Option<&NewTask>,
    fail_at: Option<u8>,
) -> Result<RegisterOutcome, RecordError> {
    let action = match next_task {
        Some(t) => NextAction::Create(t),
        None => NextAction::None,
    };
    register_followup_action(db, req, action, fail_at)
}

/// 同 `register_followup`，但下一任务的动作可以是「新建」或「改期已预生成的节点」。
pub fn register_followup_action(
    db: &Db,
    req: &RegisterRequest,
    action: NextAction<'_>,
    fail_at: Option<u8>,
) -> Result<RegisterOutcome, RecordError> {
    if !req.connect_status.is_connected()
        && (req.symptom.is_some()
            || req.adherence.is_some()
            || req.need_revisit.is_some()
            || req.feedback.as_deref().map(|s| !s.is_empty()).unwrap_or(false)
            || req.hp_tested.is_some()
            || req.hp_result.is_some()
            || req.biopsy_done.is_some()
            || req.biopsy_result.is_some())
    {
        return Err(RecordError::ClinicalFieldsNotApplicable);
    }

    db.exec_batch("SAVEPOINT tx_register;")?;
    let result = (|| -> Result<RegisterOutcome, RecordError> {
        // 1) 目标任务必须存在且仍为 pending
        let pending = db.count(
            "SELECT COUNT(*) FROM task WHERE uuid = ? AND status = 'pending' AND deleted_at IS NULL",
            &[Value::Text(req.task_uuid.to_string())],
        )?;
        if pending == 0 {
            return Err(RecordError::TaskNotPending);
        }

        // 2) 写 record
        let record_uuid = Uuid::new_v4();
        db.execute(
            "INSERT INTO record(uuid, task_uuid, contact_date, channel, connect_status, \
             symptom, adherence, need_revisit, feedback, hp_tested, hp_result, \
             biopsy_done, biopsy_result, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            &[
                Value::Text(record_uuid.to_string()),
                Value::Text(req.task_uuid.to_string()),
                Value::Text(req.contact_date.to_string()),
                Value::Text(req.channel.as_str().to_string()),
                Value::Text(req.connect_status.as_str().to_string()),
                opt(&req.symptom),
                opt(&req.adherence),
                match req.need_revisit {
                    Some(b) => Value::Int(if b { 1 } else { 0 }),
                    None => Value::Null,
                },
                opt(&req.feedback),
                match req.hp_tested {
                    Some(b) => Value::Int(if b { 1 } else { 0 }),
                    None => Value::Null,
                },
                match req.hp_result {
                    Some(r) => Value::Text(r.as_str().to_string()),
                    None => Value::Null,
                },
                match req.biopsy_done {
                    Some(b) => Value::Int(if b { 1 } else { 0 }),
                    None => Value::Null,
                },
                opt(&req.biopsy_result),
                Value::Text(now_iso()),
            ],
        )?;
        if fail_at == Some(1) {
            return Err(RecordError::Db(DbError {
                code: -99,
                msg: "注入故障 @1".into(),
                sql: None,
            }));
        }

        // 3) 关旧任务
        db.execute(
            "UPDATE task SET status = 'done', updated_at = ? WHERE uuid = ?",
            &[Value::Text(now_iso()), Value::Text(req.task_uuid.to_string())],
        )?;
        if fail_at == Some(2) {
            return Err(RecordError::Db(DbError {
                code: -99,
                msg: "注入故障 @2".into(),
                sql: None,
            }));
        }

        // 4) 后继：不生成（结束随访）/ 新建 / 改期已预生成的下一节点
        let next_uuid = match &action {
            NextAction::None => None,
            NextAction::Reschedule { task_uuid, new_due, reason } => {
                let row = db.query_one(
                    "SELECT offset_days, due_date, status FROM task WHERE uuid = ? AND deleted_at IS NULL",
                    &[Value::Text(task_uuid.to_string())],
                )?;
                let row = row.ok_or(RecordError::TaskNotPending)?;
                let offset = row[0].as_int().unwrap_or(0);
                let old_due = row[1].as_text().unwrap_or("").to_string();
                let status = row[2].as_text().unwrap_or("").to_string();
                if status != "pending" {
                    return Err(RecordError::TaskNotPending);
                }
                let new_base = new_due.add_days(-offset);
                let now = now_iso();
                db.execute(
                    "UPDATE task SET base_date = ?, due_date = ?, updated_at = ? WHERE uuid = ?",
                    &[
                        Value::Text(new_base.to_string()),
                        Value::Text(new_due.to_string()),
                        Value::Text(now.clone()),
                        Value::Text(task_uuid.to_string()),
                    ],
                )?;
                db.execute(
                    "INSERT INTO task_reschedule(uuid, task_uuid, original_date, new_date, \
                     changed_at, reason, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
                    &[
                        Value::Text(Uuid::new_v4().to_string()),
                        Value::Text(task_uuid.to_string()),
                        Value::Text(old_due),
                        Value::Text(new_due.to_string()),
                        Value::Text(now.clone()),
                        Value::Text(reason.to_string()),
                        Value::Text(now),
                    ],
                )?;
                db.execute(
                    "UPDATE record SET next_task_uuid = ? WHERE uuid = ?",
                    &[Value::Text(task_uuid.to_string()), Value::Text(record_uuid.to_string())],
                )?;
                Some(*task_uuid)
            }
            NextAction::Create(t) => {
                let uuid = Uuid::new_v4();
                db.execute(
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
                )?;
                db.execute(
                    "UPDATE record SET next_task_uuid = ? WHERE uuid = ?",
                    &[Value::Text(uuid.to_string()), Value::Text(record_uuid.to_string())],
                )?;
                Some(uuid)
            }
        };
        if fail_at == Some(3) {
            return Err(RecordError::Db(DbError {
                code: -99,
                msg: "注入故障 @3".into(),
                sql: None,
            }));
        }

        Ok(RegisterOutcome { record_uuid, next_task_uuid: next_uuid })
    })();

    match result {
        Ok(out) => {
            db.exec_batch("RELEASE tx_register;")?;
            Ok(out)
        }
        Err(e) => {
            let _ = db.exec_batch("ROLLBACK;");
            Err(e)
        }
    }
}

/// 辅助构造：把「同日重拨」的下一天任务包成 `NewTask`。
pub fn redial_task(
    visit_uuid: Uuid,
    template_uuid: Uuid,
    template_name: &str,
    node_seq: i32,
    contact_date: Date,
    kind: TaskKind,
) -> NewTask {
    NewTask {
        visit_uuid,
        template_uuid,
        template_name: template_name.to_string(),
        node_seq,
        offset_days: 1,
        base_date: contact_date,
        base_mode: crate::store::task::BaseMode::Actual,
        due_date: contact_date.add_days(1),
        task_kind: kind,
        origin: Some("redial".into()),
    }
}

fn opt(v: &Option<String>) -> Value {
    match v {
        Some(s) if !s.is_empty() => Value::Text(s.clone()),
        _ => Value::Null,
    }
}

/// 只读探测：该任务是否已有 record。
pub fn has_record(db: &Db, task_uuid: Uuid) -> Result<bool, DbError> {
    Ok(db.count(
        "SELECT COUNT(*) FROM record WHERE task_uuid = ? AND deleted_at IS NULL",
        &[Value::Text(task_uuid.to_string())],
    )? > 0)
}
