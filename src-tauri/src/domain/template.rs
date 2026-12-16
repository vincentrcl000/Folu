//! 模板间隔：把「3 个月」折算成 `offset_days`，并把它回显出来。
//!
//! 对应 `SLICE-SCHED-01`。**不接收基准日**：一旦签名里出现 `anchor`，
//! 实现者就会自然地按自然月去算，折算就此二义。将来真要日历语义，
//! 是新增 `to_days_calendar(anchor)`，不是给 `to_days` 加参数。

use crate::date::Date;

/// 上限 10 年。超过它的间隔多半是输入错误（把「天」当「月」填了）。
pub const MAX_OFFSET_DAYS: i32 = 3650;

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum Interval {
    Days(i32),
    Weeks(i32),
    Months(i32),
    Years(i32),
}

#[derive(Debug, PartialEq, Eq)]
pub enum IntervalError {
    NegativeInterval,
    IntervalTooLarge { days: i32 },
}

impl std::fmt::Display for IntervalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IntervalError::NegativeInterval => write!(f, "间隔不能为负"),
            IntervalError::IntervalTooLarge { days } => {
                write!(f, "间隔 {days} 天超过上限 {MAX_OFFSET_DAYS} 天")
            }
        }
    }
}

impl std::error::Error for IntervalError {}

impl Interval {
    /// 固定系数折算。周 = 7 天，月 = 30 天，年 = 365 天。
    pub fn to_days(self) -> Result<i32, IntervalError> {
        let days = match self {
            Interval::Days(n) => n,
            Interval::Weeks(w) => w.saturating_mul(7),
            Interval::Months(m) => m.saturating_mul(30),
            Interval::Years(y) => y.saturating_mul(365),
        };
        if days < 0 {
            return Err(IntervalError::NegativeInterval);
        }
        if days > MAX_OFFSET_DAYS {
            return Err(IntervalError::IntervalTooLarge { days });
        }
        Ok(days)
    }

    /// 回显。**同时**给出天数和医生填的说法 —— 只说「3 个月」会让医生以为它跟着日历走。
    pub fn describe_days(days: i32) -> String {
        if days % 365 == 0 && days > 0 {
            format!("{days} 天（按 {} 年、每年 365 天折算）", days / 365)
        } else if days % 30 == 0 && days > 0 {
            format!("{days} 天（按 {} 个月、每月 30 天折算）", days / 30)
        } else if days % 7 == 0 && days > 7 {
            format!("{days} 天（按 {} 周、每周 7 天折算）", days / 7)
        } else {
            format!("{days} 天")
        }
    }
}

/// 生成前预览用的一句话：`2026-01-05 + 90 天 = 2026-04-05`。
pub fn explain(base: Date, offset_days: i32) -> String {
    let due = base.add_days(offset_days as i64);
    format!("{} + {} 天 = {}", base, offset_days, due)
}
