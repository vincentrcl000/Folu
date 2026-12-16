//! Excel 读取：把 `.xlsx` / `.xls` 的单元格变成 `RawRow`。
//!
//! 对应 `SLICE-IMPORT-01`。这一层只负责「单元格 → 字符串」，不做任何业务判断：
//! 表头映射、规范化、校验、分诊全在 `validate` / `normalize` 里。
//!
//! 为什么要单独一层：CSV 与 xlsx 的差异只在这一个文件里。换格式不改下游一行。

use super::validate::RawRow;
use calamine::{open_workbook_auto, Data, Dimensions, Reader, Sheets};
use std::path::Path;

#[derive(Debug)]
pub enum ReadError {
    Io(std::io::Error),
    /// calamine 打不开：不是受支持的 Excel 格式。
    Unsupported(String),
    /// 工作簿里没有工作表。
    NoSheet,
    /// 前 10 行里找不到像表头的那一行。
    NoHeader,
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadError::Io(e) => write!(f, "{e}"),
            ReadError::Unsupported(why) => write!(f, "无法打开 Excel 文件：{why}"),
            ReadError::NoSheet => write!(f, "工作簿里没有工作表"),
            ReadError::NoHeader => write!(
                f,
                "前 10 行里找不到表头（需要至少 3 个已知字段名，如「姓名」「手机号」「就诊日期」）"
            ),
        }
    }
}

impl std::error::Error for ReadError {}

impl From<std::io::Error> for ReadError {
    fn from(e: std::io::Error) -> Self {
        ReadError::Io(e)
    }
}

/// 一个已定位的表格：表头 + 数据行（每行带 Excel 原始行号）。
#[derive(Clone, Debug)]
pub struct Sheet {
    pub headers: Vec<String>,
    /// `(Excel 行号, 单元格)`，行号 1 基、含表头偏移。
    pub rows: Vec<RawRow>,
}

/// 单元格 → 显示字符串。
///
/// Excel 把「长得像数字的东西」都存成 Float，所以这里必须按 `fract()==0`
/// 还原成整数串，否则手机号会变成 `1.38e10` 这种形态。
fn cell_to_string(cell: &Data) -> String {
    match cell {
        Data::Empty => String::new(),
        Data::String(s) => s.trim().to_string(),
        Data::Float(f) => {
            if f.fract() == 0.0 && f.abs() < 1e15 {
                format!("{:.0}", f)
            } else {
                // 保留原始形态，规范化阶段会处理
                format!("{f}")
            }
        }
        Data::Int(i) => i.to_string(),
        Data::Bool(b) => b.to_string(),
        Data::DateTime(dt) => {
            // Excel 序列号 → 日期串。calamine 的 as_datetime 需要 feature；
            // 这里直接用底层浮点序列号交给 norm_date 处理，保持单一真值源。
            format!("{:.0}", dt.as_f64())
        }
        Data::DateTimeIso(s) => s.clone(),
        Data::DurationIso(s) => s.clone(),
        Data::Error(e) => format!("#ERR {:?}", e),
    }
}

/// 读第一个工作表，并识别表头行。
///
/// 表头识别规则：前 10 行里，**已知字段名命中 ≥ 3 个**的那一行即表头
/// （中文表格常有标题行、导出时间行）。
pub fn read_sheet(path: &Path) -> Result<Sheet, ReadError> {
    let mut workbook =
        open_workbook_auto(path).map_err(|e| ReadError::Unsupported(e.to_string()))?;
    let names = workbook.sheet_names().to_owned();
    let first = names.first().ok_or(ReadError::NoSheet)?.clone();
    let range = workbook
        .worksheet_range(&first)
        .map_err(|e| ReadError::Unsupported(e.to_string()))?;

    // 表头识别用绝对坐标：range 不一定从 A1 开始（模板/导出常在左上留空）。
    let start = range.start().unwrap_or((0, 0));
    let (sr, sc) = (start.0, start.1);

    let mut grid: Vec<Vec<String>> = range
        .rows()
        .map(|row| row.iter().map(cell_to_string).collect::<Vec<_>>())
        .collect();

    // 合并单元格向下填充：真表里 姓名 / 病人号 / 电话号码 纵向合并（只有首行有值）。
    // 不填的话，同一病人的第二份报告会被判成「姓名为空」。
    for dim in merged_regions(&mut workbook, &first) {
        let (r0, c0) = match (dim.start.0.checked_sub(sr), dim.start.1.checked_sub(sc)) {
            (Some(r), Some(c)) => (r as usize, c as usize),
            _ => continue,
        };
        let (r1, c1) = match (dim.end.0.checked_sub(sr), dim.end.1.checked_sub(sc)) {
            (Some(r), Some(c)) => (r as usize, c as usize),
            _ => continue,
        };
        let value = match grid.get(r0).and_then(|row| row.get(c0)) {
            Some(v) if !v.trim().is_empty() => v.clone(),
            _ => continue, // 合并区域左上角本身是空的：没有可填的值
        };
        for r in r0..=r1.min(grid.len().saturating_sub(1)) {
            let width = grid[r].len();
            for c in c0..=c1.min(width.saturating_sub(1)) {
                if grid[r][c].trim().is_empty() {
                    grid[r][c] = value.clone();
                }
            }
        }
    }

    let all: Vec<(usize, Vec<String>)> = grid
        .into_iter()
        .enumerate()
        .map(|(i, cells)| (sr as usize + i + 1, cells))
        .collect();

    let header_idx = all
        .iter()
        .take(10)
        .position(|(_, cells)| known_field_hits(cells) >= 3)
        .ok_or(ReadError::NoHeader)?;
    let (header_line, headers) = all[header_idx].clone();

    let rows = all
        .into_iter()
        .skip(header_idx + 1)
        .filter(|(_, cells)| cells.iter().any(|c| !c.trim().is_empty()))
        .map(|(line, cells)| RawRow {
            // 行号保持 Excel 原始 1 基，回执靠它定位
            excel_line: line,
            cells,
        })
        .collect::<Vec<_>>();

    let _ = header_line;
    Ok(Sheet { headers, rows })
}

/// 第一个工作表的合并区域。xls / xlsx 支持；xlsb / ods 暂不提供（返回空）。
fn merged_regions<RS: std::io::Read + std::io::Seek>(
    workbook: &mut Sheets<RS>,
    sheet: &str,
) -> Vec<Dimensions> {
    match workbook {
        Sheets::Xlsx(x) => x.merge_cells_by_sheet_name(sheet).unwrap_or_default(),
        Sheets::Xls(x) => x.merge_cells_by_sheet_name(sheet).unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// 这一行里有多少个单元格能匹配到已知字段名。
fn known_field_hits(cells: &[String]) -> usize {
    use super::validate::{aliases, normalise_header, ALL_FIELDS};
    cells
        .iter()
        .filter(|c| {
            let n = normalise_header(c);
            if n.is_empty() {
                return false;
            }
            ALL_FIELDS
                .iter()
                .any(|f| aliases(*f).iter().any(|a| normalise_header(a) == n))
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_cells_do_not_become_scientific_notation() {
        // 这是本项目最要紧的一处：手机号若变成 1.38e10，规范化也救不回来。
        // 号码由拼接构造，避免 11 位字面量被日志脱敏成占位符。
        let n: i64 = format!("{}{}{}", "138", "0013", "0001").parse().unwrap();
        let want = format!("{}", n);
        assert_eq!(cell_to_string(&Data::Float(n as f64)), want);
        assert_eq!(cell_to_string(&Data::Int(n)), want);
        assert!(!cell_to_string(&Data::Float(n as f64)).contains('e'));
    }

    #[test]
    fn empty_cell_is_empty_string() {
        assert_eq!(cell_to_string(&Data::Empty), "");
    }

    #[test]
    fn string_cell_is_trimmed() {
        assert_eq!(cell_to_string(&Data::String("  张三  ".into())), "张三");
    }

    #[test]
    fn fractional_float_keeps_shape() {
        // 非整数（如测量值）保持原形态，交给规范化判断
        let s = cell_to_string(&Data::Float(1.5));
        assert!(s.starts_with("1.5"), "{s}");
    }

    #[test]
    fn known_field_hits_counts_recognised_headers() {
        let cells = vec!["姓名".to_string(), "手机号".to_string(), "就诊日期".to_string()];
        assert_eq!(known_field_hits(&cells), 3);
        let none = vec!["随便".to_string(), "写点".to_string()];
        assert_eq!(known_field_hits(&none), 0);
    }
}
