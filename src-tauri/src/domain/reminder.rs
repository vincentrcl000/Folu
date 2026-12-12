//! 到期提醒：汇总弹窗、托盘角标、跨天、稍后、静音。
//!
//! 对应 `SLICE-FOLLOW-02`。核心约束：**静音必须落盘**（FR-008 第三条判据），
//! 且 `apply` 永不触碰 `task` 表（「静音一次 = 漏一个病人」）。

use crate::date::Date;
use crate::store::sqlite::{Db, DbError, Value};

/// 角标只需要两个计数。抽成 trait 是为了让「断网也能算」这件事可被用例证明：
/// 实现方只可能读本地库，不可能依赖网络。
pub trait Tick {
    fn count_due(&self, today: Date) -> usize;
    fn count_overdue(&self, today: Date) -> usize;
}

/// 本地库的 `Tick` 实现。
pub struct SqlTick<'a> {
    pub db: &'a Db,
}

impl<'a> Tick for SqlTick<'a> {
    fn count_due(&self, today: Date) -> usize {
        self.db
            .count(
                "SELECT COUNT(*) FROM task WHERE status='pending' AND due_date = ? AND deleted_at IS NULL",
                &[Value::Text(today.to_string())],
            )
            .unwrap_or(0) as usize
    }
    fn count_overdue(&self, today: Date) -> usize {
        self.db
            .count(
                "SELECT COUNT(*) FROM task WHERE status='pending' AND due_date < ? AND deleted_at IS NULL",
                &[Value::Text(today.to_string())],
            )
            .unwrap_or(0) as usize
    }
}

#[derive(Clone, Debug, Default)]
pub struct ReminderState {
    pub date: Option<Date>,
    pub dismissed_at: Option<i64>,
    pub snoozed_until: Option<i64>,
}

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum ReminderAction {
    DismissToday,
    Snooze(SnoozeSpan),
}

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum SnoozeSpan {
    TenMinutes,
    OneHour,
    Tomorrow,
}

impl SnoozeSpan {
    pub fn seconds(self) -> i64 {
        match self {
            SnoozeSpan::TenMinutes => 10 * 60,
            SnoozeSpan::OneHour => 60 * 60,
            SnoozeSpan::Tomorrow => 24 * 60 * 60,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Badge {
    pub today: usize,
    pub overdue: usize,
}

impl Badge {
    pub fn total(&self) -> usize {
        self.today + self.overdue
    }
}

/// 当前 Unix 秒。`apply` / `should_popup` 收的是调用方传入的 `now`，
/// 以便用例构造任意时刻；这个助手供真正的运行时入口（命令层）取真实时间。
pub fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn load_state(db: &Db, today: Date) -> Result<ReminderState, DbError> {
    let row = db.query_one(
        "SELECT dismissed_at, snoozed_until FROM local_reminder_state WHERE date = ?",
        &[Value::Text(today.to_string())],
    )?;
    Ok(match row {
        None => ReminderState { date: Some(today), dismissed_at: None, snoozed_until: None },
        Some(r) => ReminderState {
            date: Some(today),
            dismissed_at: r[0].as_text().and_then(|s| s.parse().ok()),
            snoozed_until: r[1].as_text().and_then(|s| s.parse().ok()),
        },
    })
}

/// 应用一个提醒动作。**只写 `local_reminder_state`**，不动任何 task。
pub fn apply(
    db: &Db,
    today: Date,
    action: ReminderAction,
    now: i64,
) -> Result<ReminderState, DbError> {
    let (dismissed, snoozed) = match action {
        ReminderAction::DismissToday => (Some(now), None),
        ReminderAction::Snooze(span) => (None, Some(now + span.seconds())),
    };
    db.execute(
        "INSERT INTO local_reminder_state(date, dismissed_at, snoozed_until, updated_at) \
         VALUES (?, ?, ?, ?) \
         ON CONFLICT(date) DO UPDATE SET dismissed_at = excluded.dismissed_at, \
         snoozed_until = excluded.snoozed_until, updated_at = excluded.updated_at",
        &[
            Value::Text(today.to_string()),
            match dismissed {
                Some(v) => Value::Text(v.to_string()),
                None => Value::Null,
            },
            match snoozed {
                Some(v) => Value::Text(v.to_string()),
                None => Value::Null,
            },
            Value::Text(now.to_string()),
        ],
    )?;
    load_state(db, today)
}

/// 是否应当弹汇总。只读，不改任何状态。
pub fn should_popup(state: &ReminderState, badge: &Badge, now: i64) -> bool {
    if badge.total() == 0 {
        return false;
    }
    if state.dismissed_at.is_some() {
        return false;
    }
    if let Some(until) = state.snoozed_until {
        if until > now {
            return false;
        }
    }
    true
}

/// 角标：今日 + 逾期。只依赖本地库（断网也能工作）。
pub fn badge(today: Date, q: &dyn Tick) -> Badge {
    Badge { today: q.count_due(today), overdue: q.count_overdue(today) }
}
