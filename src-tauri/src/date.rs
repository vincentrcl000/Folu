//! 民用日期。`chrono` 不可得（网络封闭），这里按其语义实现最小子集。
//!
//! 只用公历（格里高利历），以「距 1970-01-01 的天数」为内部表示。
//! 算法取自 Howard Hinnant 的 `days_from_civil` / `civil_from_days`，
//! 对 1970±400 年范围正确，且 1582 年以前也按前推格里历计算（本项目的日期都在 2020 年以后）。

use std::fmt;

#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug)]
pub struct Date {
    /// 距 1970-01-01 的天数（可为负）。
    days: i64,
}

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub struct ParseDateError;

impl fmt::Display for ParseDateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "日期无法解析")
    }
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400; // [0, 399]
    let mp = ((m as i64) + 9) % 12; // [0, 11]
    let doy = (153 * mp + 2) / 5 + (d as i64) - 1; // [0, 365]
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy; // [0, 146096]
    era * 146097 + doe - 719468
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32; // [1, 12]
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap(y) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

impl Date {
    pub fn from_ymd(y: i64, m: u32, d: u32) -> Result<Date, ParseDateError> {
        if !(1..=12).contains(&m) || d == 0 || d > days_in_month(y, m) {
            return Err(ParseDateError);
        }
        Ok(Date { days: days_from_civil(y, m, d) })
    }

    pub fn from_days(days: i64) -> Date {
        Date { days }
    }

    pub fn days(self) -> i64 {
        self.days
    }

    pub fn ymd(self) -> (i64, u32, u32) {
        civil_from_days(self.days)
    }

    pub fn year(self) -> i64 {
        self.ymd().0
    }

    pub fn month(self) -> u32 {
        self.ymd().1
    }

    pub fn day(self) -> u32 {
        self.ymd().2
    }

    /// 纯整数加法：到期日的唯一运算方式。
    pub fn add_days(self, n: i64) -> Date {
        Date { days: self.days + n }
    }

    /// `self - other` 的天数（正数表示 self 更晚）。
    pub fn days_since(self, other: Date) -> i64 {
        self.days - other.days
    }

    /// 该月第一天。
    pub fn first_of_month(self) -> Date {
        let (y, m, _) = self.ymd();
        Date { days: days_from_civil(y, m, 1) }
    }

    /// 该月最后一天（用月份运算，**不是** +30 天）。
    pub fn last_of_month(self) -> Date {
        let (y, m, _) = self.ymd();
        Date { days: days_from_civil(y, m, days_in_month(y, m)) }
    }

    /// 下一月同日；目标月没有该日时取该月最后一天（1/31 + 1 月 = 2/28 或 2/29）。
    pub fn next_month_same_day(self) -> Date {
        let (y, m, d) = self.ymd();
        let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
        let nd = d.min(days_in_month(ny, nm));
        Date { days: days_from_civil(ny, nm, nd) }
    }

    /// 解析 `YYYY-MM-DD` / `YYYY/M/D` / `YYYY.M.D` / `YYYY年M月D日` / `YYYYMMDD`。
    pub fn parse(s: &str) -> Result<Date, ParseDateError> {
        let t: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        if t.is_empty() {
            return Err(ParseDateError);
        }
        let digits: String = t.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() == t.chars().filter(|c| c.is_ascii_digit() || "年月日/-.".contains(*c)).count()
            && digits.len() == 8
        {
            // 纯 8 位
            let y: i64 = digits[0..4].parse().map_err(|_| ParseDateError)?;
            let m: u32 = digits[4..6].parse().map_err(|_| ParseDateError)?;
            let d: u32 = digits[6..8].parse().map_err(|_| ParseDateError)?;
            return Date::from_ymd(y, m, d);
        }
        let parts: Vec<&str> = t
            .split(|c| c == '-' || c == '/' || c == '.' || c == '年' || c == '月' || c == '日')
            .filter(|p| !p.is_empty())
            .collect();
        if parts.len() != 3 {
            return Err(ParseDateError);
        }
        let y: i64 = parts[0].parse().map_err(|_| ParseDateError)?;
        let m: u32 = parts[1].parse().map_err(|_| ParseDateError)?;
        let d: u32 = parts[2].parse().map_err(|_| ParseDateError)?;
        Date::from_ymd(y, m, d)
    }

    /// Excel 序列号 → 日期（序列号 1 = 1900-01-01；Excel 的 1900 闰年 bug
    /// 使 1900-03-01 之前的偏移差 1，本项目的数据都在 1954 年后，取统一偏移 1899-12-30）。
    pub fn from_excel_serial(n: i64) -> Option<Date> {
        if !(20000..=80000).contains(&n) {
            return None;
        }
        Some(Date { days: days_from_civil(1899, 12, 30) + n })
    }

    pub fn today_local() -> Date {
        // 无 chrono / libc 时区支持：用 UTC 秒折算，并按东八区固定偏移换算。
        // V1 换 chrono 时改这一处即可。
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let local = secs + 8 * 3600;
        Date { days: local.div_euclid(86_400) }
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (y, m, d) = self.ymd();
        write!(f, "{:04}-{:02}-{:02}", y, m, d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_known_dates() {
        let d = Date::from_ymd(2026, 1, 5).unwrap();
        assert_eq!(d.to_string(), "2026-01-05");
        assert_eq!(d.ymd(), (2026, 1, 5));
    }

    #[test]
    fn epoch_is_zero() {
        assert_eq!(Date::from_ymd(1970, 1, 1).unwrap().days(), 0);
    }

    #[test]
    fn add_days_crosses_month_and_year() {
        let d = Date::from_ymd(2025, 12, 31).unwrap();
        assert_eq!(d.add_days(1).to_string(), "2026-01-01");
    }

    #[test]
    fn leap_day_exists_only_in_leap_year() {
        assert!(Date::from_ymd(2024, 2, 29).is_ok());
        assert!(Date::from_ymd(2026, 2, 29).is_err());
        assert!(Date::from_ymd(2000, 2, 29).is_ok()); // 400 整除
        assert!(Date::from_ymd(1900, 2, 29).is_err()); // 100 整除但非 400
    }

    #[test]
    fn month_bounds_use_calendar_not_thirty_days() {
        let jan = Date::from_ymd(2026, 1, 15).unwrap();
        assert_eq!(jan.first_of_month().to_string(), "2026-01-01");
        assert_eq!(jan.last_of_month().to_string(), "2026-01-31");
        let feb = Date::from_ymd(2026, 2, 10).unwrap();
        assert_eq!(feb.last_of_month().to_string(), "2026-02-28");
        let leap = Date::from_ymd(2024, 2, 10).unwrap();
        assert_eq!(leap.last_of_month().to_string(), "2024-02-29");
    }

    #[test]
    fn next_month_clamps_to_month_end() {
        assert_eq!(
            Date::from_ymd(2026, 1, 31).unwrap().next_month_same_day().to_string(),
            "2026-02-28"
        );
        assert_eq!(
            Date::from_ymd(2024, 1, 31).unwrap().next_month_same_day().to_string(),
            "2024-02-29"
        );
    }

    #[test]
    fn parses_every_supported_form() {
        let want = Date::from_ymd(2026, 1, 5).unwrap();
        for s in ["2026-01-05", "2026/1/5", "2026.1.5", "2026年1月5日", "20260105"] {
            assert_eq!(Date::parse(s).unwrap(), want, "failed on {s}");
        }
    }

    #[test]
    fn rejects_impossible_dates() {
        assert!(Date::parse("2026-02-30").is_err());
        assert!(Date::parse("2026-13-01").is_err());
        assert!(Date::parse("").is_err());
        assert!(Date::parse("不是日期").is_err());
    }

    #[test]
    fn excel_serial_maps_to_known_date() {
        // 2026-01-05 的 Excel 序列号是 46027（1900 日期系统）。
        let d = Date::from_excel_serial(46027).unwrap();
        assert_eq!(d.to_string(), "2026-01-05");
        assert!(Date::from_excel_serial(99999999).is_none());
    }
}
