//! 统计口径。**唯一实现点**：口径常量改动只改这里，界面文案也跟着变。
//!
//! 对应 `SLICE-REPORT-03`。两条硬约束：
//! * 月边界用**日历月份**，不是 `+30 天`（否则跨月会重计或漏计）；
//! * `not_visited` 与 `lost` 是两个数：前者含「还没到期的」，后者只是「已逾期且没访」。

use crate::date::Date;
use crate::store::sqlite::{Db, DbError, Value};

/// 「失访」定义：到期日在月内、当前仍 pending、且 `due_date < today`。
pub const LOST_RULE: &str = "due_in_month AND status='pending' AND due_date < today";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MonthStats {
    pub due: usize,
    pub visited: usize,
    pub not_visited: usize,
    pub lost: usize,
    pub connect_rate: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Distribution {
    pub by_template: Vec<(String, usize)>,
    pub by_connect: Vec<(String, usize)>,
    pub by_symptom: Vec<(String, usize)>,
}

/// 月区间：闭区间 `[first, last]`，不含次月 1 日。
pub fn month_range(any_day: Date) -> (Date, Date) {
    (any_day.first_of_month(), any_day.last_of_month())
}

/// 口径的人读说明（界面直接渲染这一句，不在模板里写死中文）。
pub fn caliber_text() -> String {
    format!(
        "本月视图：应访 = 到期日在本月的任务；已访 = 本月回访且接通；\
         未访 = 到期日在本月且仍待办；失访 = 到期日在本月、仍待办且已过期（{LOST_RULE}）；\
         接通率 = 已访 ÷ 本月全部回访记录。月边界按日历月划分，跨月不重计。"
    )
}

pub fn month_stats(db: &Db, any_day: Date, today: Date) -> Result<MonthStats, DbError> {
    let (first, last) = month_range(any_day);
    let (a, b) = (first.to_string(), last.to_string());

    let due = db.count(
        "SELECT COUNT(*) FROM task WHERE deleted_at IS NULL \
         AND status IN ('pending','done') AND due_date >= ? AND due_date <= ?",
        &[Value::Text(a.clone()), Value::Text(b.clone())],
    )? as usize;

    let visited = db.count(
        "SELECT COUNT(*) FROM record WHERE deleted_at IS NULL \
         AND connect_status = 'connected' AND contact_date >= ? AND contact_date <= ?",
        &[Value::Text(a.clone()), Value::Text(b.clone())],
    )? as usize;

    let not_visited = db.count(
        "SELECT COUNT(*) FROM task WHERE deleted_at IS NULL \
         AND status = 'pending' AND due_date >= ? AND due_date <= ?",
        &[Value::Text(a.clone()), Value::Text(b.clone())],
    )? as usize;

    let lost = db.count(
        "SELECT COUNT(*) FROM task WHERE deleted_at IS NULL \
         AND status = 'pending' AND due_date >= ? AND due_date <= ? AND due_date < ?",
        &[
            Value::Text(a.clone()),
            Value::Text(b.clone()),
            Value::Text(today.to_string()),
        ],
    )? as usize;

    let all_contacts = db.count(
        "SELECT COUNT(*) FROM record WHERE deleted_at IS NULL \
         AND contact_date >= ? AND contact_date <= ?",
        &[Value::Text(a), Value::Text(b)],
    )? as usize;

    let connect_rate = if all_contacts == 0 {
        0.0
    } else {
        visited as f64 / all_contacts as f64
    };

    Ok(MonthStats { due, visited, not_visited, lost, connect_rate })
}

pub fn distribution(db: &Db, any_day: Date) -> Result<Distribution, DbError> {
    let (first, last) = month_range(any_day);
    let (a, b) = (first.to_string(), last.to_string());

    let mut by_template = Vec::new();
    for row in db.query_all(
        "SELECT template_name, COUNT(*) FROM task WHERE deleted_at IS NULL \
         AND status IN ('pending','done') AND due_date >= ? AND due_date <= ? \
         GROUP BY template_name ORDER BY template_name",
        &[Value::Text(a.clone()), Value::Text(b.clone())],
    )? {
        by_template.push((
            row[0].as_text().unwrap_or("").to_string(),
            row[1].as_int().unwrap_or(0) as usize,
        ));
    }

    let mut by_connect = Vec::new();
    for row in db.query_all(
        "SELECT connect_status, COUNT(*) FROM record WHERE deleted_at IS NULL \
         AND contact_date >= ? AND contact_date <= ? GROUP BY connect_status ORDER BY connect_status",
        &[Value::Text(a.clone()), Value::Text(b.clone())],
    )? {
        by_connect.push((
            row[0].as_text().unwrap_or("").to_string(),
            row[1].as_int().unwrap_or(0) as usize,
        ));
    }

    let mut by_symptom = Vec::new();
    for row in db.query_all(
        "SELECT COALESCE(symptom,'(空)'), COUNT(*) FROM record WHERE deleted_at IS NULL \
         AND contact_date >= ? AND contact_date <= ? GROUP BY symptom ORDER BY COUNT(*) DESC",
        &[Value::Text(a), Value::Text(b)],
    )? {
        by_symptom.push((
            row[0].as_text().unwrap_or("").to_string(),
            row[1].as_int().unwrap_or(0) as usize,
        ));
    }

    Ok(Distribution { by_template, by_connect, by_symptom })
}

/// 下钻：把一个卡片数字翻译成一个 `Filter`，与卡片同一列口径。
pub fn drilldown(kind: CardKind, any_day: Date, today: Date) -> crate::domain::query::Filter {
    let (first, last) = month_range(any_day);
    let mut f = crate::domain::query::Filter::default();
    match kind {
        // 按**回访日期**过滤，与 `visited` 的计数列一致。
        CardKind::Visited => {
            f.contact_from = Some(first);
            f.contact_to = Some(last);
        }
        CardKind::NotVisited => {
            f.status = Some("pending".into());
            f.due_from = Some(first);
            f.due_to = Some(last);
        }
        CardKind::Lost => {
            f.status = Some("pending".into());
            f.due_from = Some(first);
            f.due_to = Some(today.add_days(-1));
        }
    }
    f
}

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum CardKind {
    Visited,
    NotVisited,
    Lost,
}
