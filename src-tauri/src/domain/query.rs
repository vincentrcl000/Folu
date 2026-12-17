//! 检索与筛选。**所有条件都是 AND**：加一个条件结果只减不增，
//! 医生才能预测筛选结果；OR 会让「加条件后结果变多」，筛选用法随之失效。
//!
//! 对应 `SLICE-REPORT-01`。

use crate::date::Date;
use crate::store::sqlite::{Db, DbError, Value};

#[derive(Clone, Debug, Default)]
pub struct Filter {
    pub name_like: Option<String>,
    pub phone_like: Option<String>,
    pub diagnosis_like: Option<String>,
    pub status: Option<String>,
    pub due_from: Option<Date>,
    pub due_to: Option<Date>,
    /// 回访日期区间。`visited` 卡片按 `record.contact_date` 计数，
    /// 下钻就必须按同一列过滤，否则「卡片 12 条、明细 9 条」。
    pub contact_from: Option<Date>,
    pub contact_to: Option<Date>,
}

#[derive(Clone, Debug)]
pub struct PatientRow {
    pub patient_uuid: String,
    pub name: String,
    pub phone: Option<String>,
    pub diagnosis: Option<String>,
    pub due_date: Option<Date>,
    pub status: Option<String>,
    // ---- 患者名单要显示的列（FR-013）：最近一次就诊的那份报告 ----
    pub patient_no: Option<String>,
    pub outpatient_no: Option<String>,
    pub report_date: Option<Date>,
    pub report_conclusion: Option<String>,    /// 该患者最早一条待办任务的 `due_date`（无 pending → None）。
    /// 检索页「录入回访时间」弹窗回显当前值；改期后随之变化。
    pub next_due_date: Option<Date>,

}

#[derive(Clone, Debug, Default)]
pub struct Page {
    pub rows: Vec<PatientRow>,
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
}

/// `WHERE` 的**唯一**构造点。`search` 与 `count` 都调它。
pub fn build_where(f: &Filter) -> (String, Vec<Value>) {
    let mut clauses: Vec<String> = vec![
        "p.deleted_at IS NULL".into(),
        "v.deleted_at IS NULL".into(),
    ];
    let mut params: Vec<Value> = Vec::new();

    if let Some(s) = f.name_like.as_deref().filter(|s| !s.is_empty()) {
        clauses.push("p.name LIKE ('%' || ? || '%')".into());
        params.push(Value::Text(s.to_string()));
    }
    if let Some(s) = f.phone_like.as_deref().filter(|s| !s.is_empty()) {
        clauses.push("p.phone LIKE (? || '%')".into());
        params.push(Value::Text(s.to_string()));
    }
    if let Some(s) = f.diagnosis_like.as_deref().filter(|s| !s.is_empty()) {
        clauses.push("v.diagnosis LIKE ('%' || ? || '%')".into());
        params.push(Value::Text(s.to_string()));
    }
    if let Some(s) = f.status.as_deref().filter(|s| !s.is_empty()) {
        clauses.push("t.status = ?".into());
        params.push(Value::Text(s.to_string()));
    }
    if let Some(d) = f.due_from {
        clauses.push("t.due_date >= ?".into());
        params.push(Value::Text(d.to_string()));
    }
    if let Some(d) = f.due_to {
        clauses.push("t.due_date <= ?".into());
        params.push(Value::Text(d.to_string()));
    }
    if let Some(d) = f.contact_from {
        clauses.push("r.contact_date >= ?".into());
        params.push(Value::Text(d.to_string()));
    }
    if let Some(d) = f.contact_to {
        clauses.push("r.contact_date <= ?".into());
        params.push(Value::Text(d.to_string()));
    }

    (format!("WHERE {}", clauses.join(" AND ")), params)
}

const FROM: &str = "FROM patient p \
     JOIN visit v ON v.patient_uuid = p.uuid \
     LEFT JOIN task t ON t.visit_uuid = v.uuid AND t.deleted_at IS NULL \
     LEFT JOIN record r ON r.task_uuid = t.uuid AND r.deleted_at IS NULL";

pub fn count(db: &Db, f: &Filter) -> Result<usize, DbError> {
    let (w, params) = build_where(f);
    let sql = format!("SELECT COUNT(DISTINCT p.uuid) {FROM} {w}");
    Ok(db.count(&sql, &params)? as usize)
}

/// 该患者**最近一次就诊**（`visit_date` 降序、同日按 `seq_no` 降序取第一条）。
/// 患者名单的报告时间 / 报告结论取它 —— 与病历弹窗的 `patient_info` 同源。
const LATEST_VISIT: &str = "LEFT JOIN visit lv ON lv.uuid = ( \
     SELECT v2.uuid FROM visit v2 WHERE v2.patient_uuid = p.uuid AND v2.deleted_at IS NULL \
     ORDER BY v2.visit_date DESC, v2.seq_no DESC LIMIT 1)";

pub fn search(db: &Db, f: &Filter, offset: usize, limit: usize) -> Result<Page, DbError> {
    let (w, params) = build_where(f);
    let total = count(db, f)?;
    let sql = format!(
        "SELECT p.uuid, p.name, p.phone, v.diagnosis, t.due_date, t.status, \
         p.patient_no, lv.outpatient_no, lv.report_date, lv.report_conclusion, \
         (SELECT MIN(t2.due_date) FROM task t2 JOIN visit v2 ON v2.uuid = t2.visit_uuid \
          WHERE v2.patient_uuid = p.uuid AND t2.status = 'pending' \
          AND t2.deleted_at IS NULL AND v2.deleted_at IS NULL) \
         {FROM} {LATEST_VISIT} {w} \
         GROUP BY p.uuid ORDER BY p.name LIMIT {limit} OFFSET {offset}"
    );
    let rows = db
        .query_all(&sql, &params)?
        .into_iter()
        .map(|r| PatientRow {
            patient_uuid: r[0].as_text().unwrap_or("").to_string(),
            name: r[1].as_text().unwrap_or("").to_string(),
            phone: r[2].as_text().map(|s| s.to_string()),
            diagnosis: r[3].as_text().map(|s| s.to_string()),
            due_date: r[4].as_text().and_then(|s| Date::parse(s).ok()),
            status: r[5].as_text().map(|s| s.to_string()),
            patient_no: r[6].as_text().map(|s| s.to_string()),
            outpatient_no: r[7].as_text().map(|s| s.to_string()),
            report_date: r[8].as_text().and_then(|s| Date::parse(s).ok()),
            report_conclusion: r[9].as_text().map(|s| s.to_string()),            next_due_date: r[10].as_text().and_then(|s| Date::parse(s).ok()),

        })
        .collect();
    Ok(Page { rows, total, offset, limit })
}
