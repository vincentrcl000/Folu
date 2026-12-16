//! 脏数据规范化。**必须先规范化、后校验**：否则「带空格的手机号」会被判成格式错误，
//! 医生看到的原因与真实原因不符。
//!
//! 对应 `SLICE-IMPORT-02`。

use crate::date::Date;
use crate::store::patient::Gender;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowError {
    PhoneFormat { raw: String },
    DateUnparseable { raw: String },
    GenderUnknown { raw: String },
    NameMissing,
    PatientKeyMissing,
    UnknownTemplate { name: String },
    /// 回访时间 / 回访反馈 只填了其中一个。
    FollowupIncomplete,
    DuplicateInFile { first_line: usize },
    ClinicalFieldsNotApplicable,
    FeedbackRequired,
    FutureDate { raw: String },
}

impl std::fmt::Display for RowError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RowError::PhoneFormat { raw } => write!(f, "手机号格式不正确（{raw}）"),
            RowError::DateUnparseable { raw } => write!(f, "日期无法解析（{raw}）"),
            RowError::GenderUnknown { raw } => write!(f, "性别「{raw}」无法识别"),
            RowError::NameMissing => write!(f, "姓名不能为空"),
            RowError::PatientKeyMissing => write!(f, "手机号与出生日期至少填一个"),
            RowError::UnknownTemplate { name } => write!(f, "模板「{name}」不存在"),
            RowError::FollowupIncomplete => {
                write!(f, "回访时间与回访反馈要一起填（只填了其中一个）")
            }
            RowError::DuplicateInFile { first_line } => write!(f, "与第 {first_line} 行重复"),
            RowError::ClinicalFieldsNotApplicable => {
                write!(f, "未接通时不应填写临床字段")
            }
            RowError::FeedbackRequired => write!(f, "已接通时必须填写回访结论"),
            RowError::FutureDate { raw } => write!(f, "日期 {raw} 在未来"),
        }
    }
}

/// 全角 → 半角、去零宽字符、trim、合并内部空白。
pub fn norm_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        match c {
            '\u{FF01}'..='\u{FF5E}' => {
                out.push(char::from_u32(c as u32 - 0xFEE0).unwrap_or(c));
            }
            '\u{3000}' => out.push(' '),
            '\u{200B}' | '\u{FEFF}' => {}
            _ => out.push(c),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 手机号：去分隔符、去 `+86`、展开科学计数法，必须匹配 `1[3-9]xxxxxxxxx`。
pub fn norm_phone(raw: &str) -> Result<String, RowError> {
    let t = norm_text(raw);
    if t.is_empty() {
        return Err(RowError::PhoneFormat { raw: raw.to_string() });
    }
    // Excel 把长数字转成 1.38E+10 这类科学计数法
    let digits = if t.contains('e') || t.contains('E') {
        match t.parse::<f64>() {
            Ok(v) if v.is_finite() && v > 0.0 => format!("{:.0}", v),
            _ => return Err(RowError::PhoneFormat { raw: raw.to_string() }),
        }
    } else {
        t.replace([' ', '-', '(', ')', '\t'], "")
    };
    let digits = digits
        .strip_prefix("+86")
        .or_else(|| digits.strip_prefix("0086"))
        .unwrap_or(&digits)
        .to_string();
    let second = digits.as_bytes().get(1).copied().unwrap_or(0);
    let ok = digits.len() == 11
        && digits.chars().all(|c| c.is_ascii_digit())
        && digits.starts_with('1')
        && (b'3'..=b'9').contains(&second);
    if ok {
        Ok(digits)
    } else {
        Err(RowError::PhoneFormat { raw: raw.to_string() })
    }
}

/// 日期：依次尝试分隔符形态、8 位纯数字、Excel 序列号。
pub fn norm_date(raw: &str) -> Result<Date, RowError> {
    let t = norm_text(raw);
    if t.is_empty() {
        return Err(RowError::DateUnparseable { raw: raw.to_string() });
    }
    if let Ok(d) = Date::parse(&t) {
        return Ok(d);
    }
    if t.chars().all(|c| c.is_ascii_digit()) {
        if t.len() == 8 {
            if let Ok(d) = Date::parse(&t) {
                return Ok(d);
            }
        }
        if let Ok(n) = t.parse::<i64>() {
            if let Some(d) = Date::from_excel_serial(n) {
                return Ok(d);
            }
        }
    }
    Err(RowError::DateUnparseable { raw: raw.to_string() })
}

pub fn norm_gender(raw: &str) -> Result<Gender, RowError> {
    let t = norm_text(raw);
    Gender::parse(&t).ok_or(RowError::GenderUnknown { raw: raw.to_string() })
}

pub fn norm_opt_date(raw: Option<&str>) -> Result<Option<Date>, RowError> {
    match raw.map(str::trim) {
        None | Some("") => Ok(None),
        Some(s) => norm_date(s).map(Some),
    }
}

pub fn norm_opt_phone(raw: Option<&str>) -> Result<Option<String>, RowError> {
    match raw.map(str::trim) {
        None | Some("") => Ok(None),
        Some(s) => norm_phone(s).map(Some),
    }
}
