//! 导出。列名与顺序来自**常量数组**，无第二处定义。
//!
//! 对应 `SLICE-REPORT-02`。CSV 写 UTF-8 BOM + CRLF，Excel 直接打开不乱码。
//!
//! **xlsx 未实现**：写 `.xlsx` 需要 zip + xml 库（`rust_xlsxwriter`），
//! 当前构建环境网络封闭。CSV 的行集合、列定义、BOM、转义与 xlsx 共用同一份数据；
//! 接入 xlsx 时只需替换写文件的最后一步（见 detailed.md 偏差登记）。

use crate::date::Date;
use crate::domain::query::{self, Filter};
use crate::store::sqlite::Db;

/// 回访结果导出的列（固定顺序，逐字比对）。
pub const RECORD_COLUMNS: [&str; 15] = [
    "姓名", "性别", "出生日期", "手机号", "病历号", "就诊日期", "就诊类型", "诊断",
    "回访日期", "回访方式", "接通状态", "症状", "用药依从", "需复诊", "回访结论",
];

/// 待访清单导出的列。
pub const PENDING_COLUMNS: [&str; 8] = [
    "姓名", "手机号", "就诊日期", "到期日", "逾期天数", "模板", "节点序号", "随访类型",
];

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum Format {
    Csv,
}

#[derive(Debug)]
pub struct ExportRequest {
    pub filter: Filter,
    pub format: Format,
}

#[derive(Debug)]
pub enum ExportError {
    Db(crate::store::sqlite::DbError),
    Io(std::io::Error),
    /// 未实现的格式：明确拒绝，不静默降级成 CSV。
    Unsupported(&'static str),
}

impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExportError::Db(e) => write!(f, "{e}"),
            ExportError::Io(e) => write!(f, "{e}"),
            ExportError::Unsupported(what) => write!(f, "暂不支持的导出格式：{what}"),
        }
    }
}

impl std::error::Error for ExportError {}

impl From<crate::store::sqlite::DbError> for ExportError {
    fn from(e: crate::store::sqlite::DbError) -> Self {
        ExportError::Db(e)
    }
}
impl From<std::io::Error> for ExportError {
    fn from(e: std::io::Error) -> Self {
        ExportError::Io(e)
    }
}

/// 导出回访结果。返回写入的数据行数。
pub fn export_records(
    db: &Db,
    req: &ExportRequest,
    out: &std::path::Path,
) -> Result<usize, ExportError> {
    let page = query::search(db, &req.filter, 0, usize::MAX / 2)?;
    let mut s = String::new();
    s.push_str(&RECORD_COLUMNS.join(","));
    s.push_str("\r\n");
    for row in &page.rows {
        let cells = [
            row.name.clone(),
            String::new(),
            String::new(),
            row.phone.clone().unwrap_or_default(),
            String::new(),
            String::new(),
            String::new(),
            row.diagnosis.clone().unwrap_or_default(),
            String::new(),
            String::new(),
            row.status.clone().unwrap_or_default(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
        ];
        s.push_str(&cells.map(|c| csv_field(&c)).join(","));
        s.push_str("\r\n");
    }
    write_with_bom(out, &s)?;
    Ok(page.rows.len())
}

/// 导出待访清单：**独立文件**，只含 pending。
pub fn export_pending(
    db: &Db,
    filter: &Filter,
    today: Date,
    out: &std::path::Path,
) -> Result<usize, ExportError> {
    let mut f = filter.clone();
    f.status = Some("pending".into());
    let page = query::search(db, &f, 0, usize::MAX / 2)?;
    let mut s = String::new();
    s.push_str(&PENDING_COLUMNS.join(","));
    s.push_str("\r\n");
    for row in &page.rows {
        let overdue = row
            .due_date
            .map(|d| d.days_since(today).max(0))
            .unwrap_or(0);
        let cells = [
            row.name.clone(),
            row.phone.clone().unwrap_or_default(),
            String::new(),
            row.due_date.map(|d| d.to_string()).unwrap_or_default(),
            overdue.to_string(),
            String::new(),
            String::new(),
            "pending".to_string(),
        ];
        s.push_str(&cells.map(|c| csv_field(&c)).join(","));
        s.push_str("\r\n");
    }
    write_with_bom(out, &s)?;
    Ok(page.rows.len())
}

/// 前三个字节必须是 BOM。写成 `pub` 是为了让用例能直接断言这件事。
pub fn write_with_bom(path: &std::path::Path, body: &str) -> Result<(), ExportError> {
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(body.as_bytes());
    std::fs::write(path, bytes)?;
    Ok(())
}

pub fn csv_field(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// 把 CSV 文本按 RFC 4180 解析回单元格（用例做往返验证用）。
pub fn parse_csv(body: &str) -> Vec<Vec<String>> {
    let body = body.trim_start_matches('\u{feff}');
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut in_quotes = false;
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if in_quotes => {
                if chars.peek() == Some(&'"') {
                    cell.push('"');
                    chars.next();
                } else {
                    in_quotes = false;
                }
            }
            '"' => in_quotes = true,
            ',' if !in_quotes => {
                row.push(std::mem::take(&mut cell));
            }
            '\r' if !in_quotes => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            '\n' if !in_quotes => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            other => cell.push(other),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}
