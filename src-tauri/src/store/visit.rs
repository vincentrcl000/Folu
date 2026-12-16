//! visit repository：唯一键含 `seq_no`、软删过滤、作废级联。
//!
//! 对应 `SLICE-STORE-02` 的后半段。两条硬约束：
//! * 同类型同日真的来了两次 → 用 `seq_no` 表达，不是靠覆盖或加后缀；
//! * 作废 visit 必须**在同一事务内**把它名下 pending task 转 cancelled（架构不变量 2）。

use crate::date::Date;
use crate::store::guard::where_live;
use crate::store::sqlite::{Db, DbError, Value};
use crate::uuid::Uuid;

#[derive(Clone, Debug)]
pub struct NewVisit {
    pub patient_uuid: Uuid,
    pub visit_date: Date,
    pub visit_type: String,
    /// 门诊号（如 D1712842）。来自登记表，唯一标识一份报告。
    pub outpatient_no: Option<String>,
    /// 报告时间。与就诊日期是两件事：就诊当天出报告、或几天后才出。
    pub report_date: Option<Date>,
    /// 报告结论（自由文本，如「慢性萎缩性胃炎O1 胃窦溃疡（H1期）」）。
    pub report_conclusion: Option<String>,
    pub chief_complaint: Option<String>,
    pub diagnosis: Option<String>,
    pub endoscopy: Option<String>,
    pub pathology: Option<String>,
    pub hp_status: Option<String>,
    pub treatment: Option<String>,
    pub memo: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Visit {
    pub uuid: Uuid,
    pub patient_uuid: Uuid,
    pub visit_date: Date,
    pub visit_type: String,
    pub seq_no: i32,
    pub outpatient_no: Option<String>,
    pub report_date: Option<Date>,
    pub report_conclusion: Option<String>,
    pub diagnosis: Option<String>,
    pub deleted: bool,
}

#[derive(Debug)]
pub enum VisitError {
    Db(DbError),
    NotFound,
    /// 该 `(patient, date, type)` 已用过的最大 seq_no 之后才能插入。
    SeqConflict,
}

impl std::fmt::Display for VisitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VisitError::Db(e) => write!(f, "{e}"),
            VisitError::NotFound => write!(f, "就诊不存在或已作废"),
            VisitError::SeqConflict => write!(f, "同类型同日就诊序号冲突"),
        }
    }
}

impl std::error::Error for VisitError {}

impl From<DbError> for VisitError {
    fn from(e: DbError) -> Self {
        VisitError::Db(e)
    }
}

fn now_iso() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs().to_string())
        .unwrap_or_else(|_| "0".into())
}

pub struct VisitRepo<'a> {
    db: &'a Db,
}

impl<'a> VisitRepo<'a> {
    pub fn new(db: &'a Db) -> Self {
        VisitRepo { db }
    }

    /// 该患者该日期该类型下已用的最大 seq_no（0 表示还没有）。
    pub fn max_seq_no(
        &self,
        patient: Uuid,
        date: Date,
        kind: &str,
    ) -> Result<i32, VisitError> {
        let n = self.db.count(
            &format!(
                "SELECT COALESCE(MAX(seq_no), 0) FROM visit {}",
                where_live("patient_uuid = ? AND visit_date = ? AND visit_type = ?")
            ),
            &[
                Value::Text(patient.to_string()),
                Value::Text(date.to_string()),
                Value::Text(kind.to_string()),
            ],
        )?;
        Ok(n as i32)
    }

    /// 插入一次就诊。`seq_no` 由调用方决定（默认 1；「另建一条」时传 max+1）。
    pub fn insert(&self, v: &NewVisit, seq_no: i32) -> Result<Uuid, VisitError> {
        let uuid = Uuid::new_v4();
        let res = self.db.execute(
            "INSERT INTO visit(uuid, patient_uuid, visit_date, visit_type, seq_no, \
             outpatient_no, report_date, report_conclusion, \
             chief_complaint, diagnosis, endoscopy, pathology, hp_status, treatment, memo, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            &[
                Value::Text(uuid.to_string()),
                Value::Text(v.patient_uuid.to_string()),
                Value::Text(v.visit_date.to_string()),
                Value::Text(v.visit_type.clone()),
                Value::Int(seq_no as i64),
                opt(&v.outpatient_no),
                match v.report_date {
                    Some(d) => Value::Text(d.to_string()),
                    None => Value::Null,
                },
                opt(&v.report_conclusion),
                opt(&v.chief_complaint),
                opt(&v.diagnosis),
                opt(&v.endoscopy),
                opt(&v.pathology),
                opt(&v.hp_status),
                opt(&v.treatment),
                opt(&v.memo),
                Value::Text(now_iso()),
            ],
        );
        match res {
            Ok(_) => Ok(uuid),
            Err(e) if e.is_unique_violation() => Err(VisitError::SeqConflict),
            Err(e) => Err(VisitError::Db(e)),
        }
    }

    /// 作废：软删 visit **并**在同一事务内把它名下 pending task 置 cancelled。
    ///
    /// 返回被取消的 task 数。这是软删 visit 的**唯一**合法入口 —— 绕过它直接
    /// `UPDATE visit SET deleted_at` 会留下「指向已作废 visit 的待办任务」。
    pub fn void(&self, visit_uuid: Uuid, _reason: &str) -> Result<usize, VisitError> {
        self.db.exec_batch("SAVEPOINT tx_void;")?;
        let result = (|| -> Result<usize, VisitError> {
            let now = now_iso();
            let changed = self.db.execute(
                "UPDATE visit SET deleted_at = ?, updated_at = ? WHERE uuid = ? AND deleted_at IS NULL",
                &[
                    Value::Text(now.clone()),
                    Value::Text(now.clone()),
                    Value::Text(visit_uuid.to_string()),
                ],
            )?;
            if changed == 0 {
                return Err(VisitError::NotFound);
            }
            let cancelled = self.db.execute(
                "UPDATE task SET status = 'cancelled', updated_at = ? \
                 WHERE visit_uuid = ? AND status = 'pending' AND deleted_at IS NULL",
                &[Value::Text(now), Value::Text(visit_uuid.to_string())],
            )?;
            Ok(cancelled)
        })();

        match result {
            Ok(n) => {
                self.db.exec_batch("RELEASE tx_void;")?;
                Ok(n)
            }
            Err(e) => {
                let _ = self.db.exec_batch("ROLLBACK;");
                Err(e)
            }
        }
    }

    pub fn get(&self, uuid: Uuid) -> Result<Option<Visit>, VisitError> {
        let sql = format!(
            "SELECT uuid, patient_uuid, visit_date, visit_type, seq_no, diagnosis, \
             outpatient_no, report_date, report_conclusion, \
             CASE WHEN deleted_at IS NULL THEN 0 ELSE 1 END FROM visit {}",
            where_live("uuid = ?")
        );
        let row = self.db.query_one(&sql, &[Value::Text(uuid.to_string())])?;
        Ok(row.map(|r| Visit {
            uuid: r[0].as_text().and_then(Uuid::parse).expect("uuid"),
            patient_uuid: r[1].as_text().and_then(Uuid::parse).expect("patient_uuid"),
            visit_date: r[2].as_text().and_then(|s| Date::parse(s).ok()).expect("visit_date"),
            visit_type: r[3].as_text().unwrap_or("").to_string(),
            seq_no: r[4].as_int().unwrap_or(1) as i32,
            diagnosis: r[5].as_text().map(|s| s.to_string()),
            outpatient_no: r[6].as_text().map(|s| s.to_string()),
            report_date: r[7].as_text().and_then(|s| Date::parse(s).ok()),
            report_conclusion: r[8].as_text().map(|s| s.to_string()),
            deleted: r[9].as_int().unwrap_or(0) != 0,
        }))
    }

    /// 该 visit 名下仍为 pending 的 task 数（架构不变量 2 的断言入口）。
    pub fn pending_tasks(&self, visit_uuid: Uuid) -> Result<i64, VisitError> {
        Ok(self.db.count(
            &format!("SELECT COUNT(*) FROM task {}", where_live("visit_uuid = ? AND status = 'pending'")),
            &[Value::Text(visit_uuid.to_string())],
        )?)
    }
}

fn opt(v: &Option<String>) -> Value {
    match v {
        Some(s) if !s.is_empty() => Value::Text(s.clone()),
        _ => Value::Null,
    }
}
