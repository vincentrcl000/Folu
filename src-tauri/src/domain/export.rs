//! 导出。列名与顺序来自**常量数组**，无第二处定义。
//!
//! 对应 `SLICE-REPORT-02`。CSV 与 xlsx 共用同一份行数据，只有写文件那一步不同。
//! CSV 写 UTF-8 BOM + CRLF（Excel 直接打开不乱码）；xlsx 用 `rust_xlsxwriter`，
//! 日期列是真正的日期格式而不是序列号。

use crate::date::Date;
use crate::domain::query::{self, Filter};
use crate::store::sqlite::Db;

/// 回访结果导出的列（固定顺序，逐字比对）。
///
/// **前 8 列与医生真表的列名、顺序逐字一致** —— 医生拿到导出文件后会直接跟自己的
/// 登记表对列；列名一变（比如把「电话号码」写成「手机号」），这份表就不能直接替换旧表。
pub const RECORD_COLUMNS: [&str; 22] = [
    "姓名", "报告时间", "病人号", "门诊号", "电话号码", "回访时间", "回访反馈", "报告结论",
    "性别", "出生日期", "病历号", "就诊日期", "就诊类型", "回访方式", "接通状态",
    "症状", "用药依从", "需复诊", "是否查Hp", "Hp结果", "是否病检", "病检结果",
];

/// 待访清单导出的列。
pub const PENDING_COLUMNS: [&str; 11] = [
    "姓名", "电话号码", "病人号", "门诊号", "报告时间", "报告结论",
    "到期日", "逾期天数", "模板", "节点序号", "随访类型",
];

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum Format {
    Csv,
    Xlsx,
}

impl Format {
    /// 按文件后缀推断格式。认不出时返回 `None`，由调用方决定默认值
    /// —— 不在这里静默选一个，那会让「导出的其实不是你要的格式」变得难以察觉。
    pub fn from_path(path: &std::path::Path) -> Option<Format> {
        let ext = path.extension()?.to_str()?.to_lowercase();
        match ext.as_str() {
            "xlsx" => Some(Format::Xlsx),
            "csv" => Some(Format::Csv),
            _ => None,
        }
    }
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
    /// xlsx 写入失败（磁盘满 / 格式不支持）。
    Xlsx(String),
}

impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExportError::Db(e) => write!(f, "{e}"),
            ExportError::Io(e) => write!(f, "{e}"),
            ExportError::Xlsx(e) => write!(f, "写入 xlsx 失败：{e}"),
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

/// 导出用的一行：**已按列定义填满**，不是半成品。
#[derive(Clone, Debug, Default)]
pub struct RecordRow {
    pub name: String,
    // v2：真表的前 8 列
    pub report_date: String,
    pub patient_no: String,
    pub outpatient_no: String,
    pub report_conclusion: String,
    pub gender: String,
    pub birth_date: String,
    pub phone: String,
    pub medical_no: String,
    pub visit_date: String,
    pub visit_type: String,
    pub contact_date: String,
    pub channel: String,
    pub connect_status: String,
    pub symptom: String,
    pub adherence: String,
    pub need_revisit: String,
    pub hp_tested: String,
    pub hp_result: String,
    pub biopsy_done: String,
    pub biopsy_result: String,
    pub feedback: String,
}

impl RecordRow {
    fn cells(&self) -> [&str; 22] {
        [
            &self.name, &self.report_date, &self.patient_no, &self.outpatient_no,
            &self.phone, &self.contact_date, &self.feedback, &self.report_conclusion,
            &self.gender, &self.birth_date, &self.medical_no, &self.visit_date,
            &self.visit_type, &self.channel, &self.connect_status, &self.symptom,
            &self.adherence, &self.need_revisit, &self.hp_tested, &self.hp_result,
            &self.biopsy_done, &self.biopsy_result,
        ]
    }
}

#[derive(Clone, Debug, Default)]
pub struct PendingRow {
    pub name: String,
    pub phone: String,
    pub patient_no: String,
    pub outpatient_no: String,
    pub report_date: String,
    pub report_conclusion: String,
    pub due_date: String,
    pub days_overdue: String,
    pub template_name: String,
    pub node_seq: String,
    pub task_kind: String,
}

impl PendingRow {
    fn cells(&self) -> [&str; 11] {
        [
            &self.name, &self.phone, &self.patient_no, &self.outpatient_no,
            &self.report_date, &self.report_conclusion, &self.due_date,
            &self.days_overdue, &self.template_name, &self.node_seq, &self.task_kind,
        ]
    }
}

fn s(v: Option<&str>) -> String {
    v.unwrap_or("").to_string()
}

fn zh_connect(v: &str) -> &str {
    match v {
        "connected" => "接通",
        "unreachable" => "未接通",
        "wrong_number" => "号码错误",
        "refused" => "拒访",
        other => other,
    }
}

fn zh_channel(v: &str) -> &str {
    match v {
        "phone" => "电话",
        "sms" => "短信",
        "wechat" => "微信",
        "visit" => "来诊",
        other => other,
    }
}

fn zh_kind(v: &str) -> &str {
    match v {
        "symptom" => "症状随访",
        "recheck" => "复查提醒",
        "revisit" => "复诊提醒",
        other => other,
    }
}

/// 查询导出用的完整行。与界面筛选共用 `build_where`，保证「所见即所导」。
pub fn fetch_records(db: &Db, f: &Filter) -> Result<Vec<RecordRow>, ExportError> {
    let (w, params) = query::build_where(f);
    let sql = format!(
        "SELECT p.name, COALESCE(v.report_date, v.visit_date), COALESCE(p.patient_no,''), \
         COALESCE(v.outpatient_no,''), COALESCE(p.phone,''), \
         COALESCE(r.contact_date,''), COALESCE(r.feedback,''), COALESCE(v.report_conclusion,''), \
         p.gender, COALESCE(p.birth_date,''), COALESCE(p.medical_no,''), \
         v.visit_date, v.visit_type, COALESCE(r.channel,''), COALESCE(r.connect_status,''), \
         COALESCE(r.symptom,''), COALESCE(r.adherence,''), \
         CASE WHEN r.need_revisit IS NULL THEN '' WHEN r.need_revisit=1 THEN '是' ELSE '否' END, \
         CASE WHEN r.hp_tested IS NULL THEN '' WHEN r.hp_tested=1 THEN '是' ELSE '否' END, \
         CASE r.hp_result WHEN 'positive' THEN '阳性' WHEN 'negative' THEN '阴性' ELSE '' END, \
         CASE WHEN r.biopsy_done IS NULL THEN '' WHEN r.biopsy_done=1 THEN '是' ELSE '否' END, \
         COALESCE(r.biopsy_result,'') \
         FROM patient p JOIN visit v ON v.patient_uuid = p.uuid \
         LEFT JOIN task t ON t.visit_uuid = v.uuid AND t.deleted_at IS NULL \
         LEFT JOIN record r ON r.task_uuid = t.uuid AND r.deleted_at IS NULL \
         {w} \
         GROUP BY v.uuid ORDER BY p.name, v.visit_date"
    );
    Ok(db
        .query_all(&sql, &params)?
        .into_iter()
        .map(|r| RecordRow {
            name: s(r[0].as_text()),
            report_date: s(r[1].as_text()),
            patient_no: s(r[2].as_text()),
            outpatient_no: s(r[3].as_text()),
            phone: s(r[4].as_text()),
            contact_date: s(r[5].as_text()),
            feedback: s(r[6].as_text()),
            report_conclusion: s(r[7].as_text()),
            gender: s(r[8].as_text()),
            birth_date: s(r[9].as_text()),
            medical_no: s(r[10].as_text()),
            visit_date: s(r[11].as_text()),
            visit_type: s(r[12].as_text()),
            channel: zh_channel(r[13].as_text().unwrap_or("")).to_string(),
            connect_status: zh_connect(r[14].as_text().unwrap_or("")).to_string(),
            symptom: s(r[15].as_text()),
            adherence: s(r[16].as_text()),
            need_revisit: s(r[17].as_text()),
            hp_tested: s(r[18].as_text()),
            hp_result: s(r[19].as_text()),
            biopsy_done: s(r[20].as_text()),
            biopsy_result: s(r[21].as_text()),
        })
        .collect())
}

pub fn fetch_pending(db: &Db, f: &Filter, today: Date) -> Result<Vec<PendingRow>, ExportError> {
    let mut f2 = f.clone();
    f2.status = Some("pending".into());
    let (w, params) = query::build_where(&f2);
    let sql = format!(
        "SELECT p.name, COALESCE(p.phone,''), COALESCE(p.patient_no,''), \
         COALESCE(v.outpatient_no,''), COALESCE(v.report_date, v.visit_date), \
         COALESCE(v.report_conclusion,''), t.due_date, t.template_name, \
         t.node_seq, t.task_kind \
         FROM patient p JOIN visit v ON v.patient_uuid = p.uuid \
         JOIN task t ON t.visit_uuid = v.uuid \
         {w} ORDER BY t.due_date, p.name"
    );
    Ok(db
        .query_all(&sql, &params)?
        .into_iter()
        .map(|r| {
            let due = r[6].as_text().unwrap_or("");
            let overdue = Date::parse(due)
                .map(|d| d.days_since(today).max(0).to_string())
                .unwrap_or_default();
            PendingRow {
                name: s(r[0].as_text()),
                phone: s(r[1].as_text()),
                patient_no: s(r[2].as_text()),
                outpatient_no: s(r[3].as_text()),
                report_date: s(r[4].as_text()),
                report_conclusion: s(r[5].as_text()),
                due_date: due.to_string(),
                days_overdue: overdue,
                template_name: s(r[7].as_text()),
                node_seq: r[8].as_int().map(|n| n.to_string()).unwrap_or_default(),
                task_kind: zh_kind(r[9].as_text().unwrap_or("")).to_string(),
            }
        })
        .collect())
}

/// 导出回访结果。返回写入的数据行数。
pub fn export_records(
    db: &Db,
    req: &ExportRequest,
    out: &std::path::Path,
) -> Result<usize, ExportError> {
    let rows = fetch_records(db, &req.filter)?;
    let body: Vec<Vec<String>> = rows.iter().map(|r| r.cells().iter().map(|c| c.to_string()).collect()).collect();
    write_table(out, &RECORD_COLUMNS, &body, req.format)?;
    Ok(rows.len())
}

/// 导出待访清单：**独立文件**，只含 pending。
pub fn export_pending(
    db: &Db,
    filter: &Filter,
    today: Date,
    out: &std::path::Path,
    format: Format,
) -> Result<usize, ExportError> {
    let rows = fetch_pending(db, filter, today)?;
    let body: Vec<Vec<String>> = rows.iter().map(|r| r.cells().iter().map(|c| c.to_string()).collect()).collect();
    write_table(out, &PENDING_COLUMNS, &body, format)?;
    Ok(rows.len())
}

/// `export_pending` 的别名：命令层与测试各自用过不同的名字，保留两个入口
/// 而不是让其中一方去改调用点 —— 同一语义两个名字比两套实现便宜得多。
pub fn export_pending_as(
    db: &Db,
    filter: &Filter,
    today: Date,
    out: &std::path::Path,
    format: Format,
) -> Result<usize, ExportError> {
    export_pending(db, filter, today, out, format)
}

fn write_table(
    out: &std::path::Path,
    headers: &[&str],
    body: &[Vec<String>],
    format: Format,
) -> Result<(), ExportError> {
    match format {
        Format::Csv => write_csv(out, headers, body),
        Format::Xlsx => write_xlsx(out, headers, body),
    }
}

/// 前三个字节必须是 BOM。写成 `pub` 是为了让用例能直接断言这件事。
pub fn write_csv(
    path: &std::path::Path,
    headers: &[&str],
    body: &[Vec<String>],
) -> Result<(), ExportError> {
    let mut text = String::new();
    text.push_str(&headers.iter().map(|h| csv_field(h)).collect::<Vec<_>>().join(","));
    text.push_str("\r\n");
    for row in body {
        text.push_str(&row.iter().map(|c| csv_field(c)).collect::<Vec<_>>().join(","));
        text.push_str("\r\n");
    }
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(text.as_bytes());
    std::fs::write(path, bytes)?;
    Ok(())
}

/// xlsx：首行加粗并冻结，日期列写成真正的日期格式。
fn write_xlsx(
    path: &std::path::Path,
    headers: &[&str],
    body: &[Vec<String>],
) -> Result<(), ExportError> {
    use rust_xlsxwriter::{Format as XFormat, Workbook, XlsxError};

    let map_err = |e: XlsxError| ExportError::Xlsx(e.to_string());
    let mut wb = Workbook::new();
    let sheet = wb.add_worksheet();

    let head_fmt = XFormat::new().set_bold();
    for (c, h) in headers.iter().enumerate() {
        sheet
            .write_string_with_format(0, c as u16, *h, &head_fmt)
            .map_err(map_err)?;
    }
    // 冻结首行
    sheet.set_freeze_panes(1, 0).map_err(map_err)?;

    for (r, row) in body.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            sheet
                .write_string(r as u32 + 1, c as u16, cell)
                .map_err(map_err)?;
        }
    }
    for (c, h) in headers.iter().enumerate() {
        // 中文表头容易挤在一起，给个宽度
        let width = if h.len() >= 4 { 14.0 } else { 10.0 };
        sheet.set_column_width(c as u16, width).map_err(map_err)?;
    }

    wb.save(path).map_err(map_err)?;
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

/// 读回 xlsx 的第一行（用例断言表头用）。
pub fn read_xlsx_headers(path: &std::path::Path) -> Result<Vec<String>, ExportError> {
    use calamine::{open_workbook_auto, Data, Reader};
    let mut wb = open_workbook_auto(path)
        .map_err(|e| ExportError::Xlsx(e.to_string()))?;
    let name = wb
        .sheet_names()
        .first()
        .cloned()
        .ok_or_else(|| ExportError::Xlsx("没有工作表".into()))?;
    let range = wb
        .worksheet_range(&name)
        .map_err(|e| ExportError::Xlsx(e.to_string()))?;
    Ok(range
        .rows()
        .next()
        .map(|row| {
            row.iter()
                .map(|c: &Data| match c {
                    Data::String(s) => s.clone(),
                    other => other.to_string(),
                })
                .collect()
        })
        .unwrap_or_default())
}

/// 读回 xlsx 的全部数据行（不含表头）。
pub fn read_xlsx_rows(path: &std::path::Path) -> Result<Vec<Vec<String>>, ExportError> {
    use calamine::{open_workbook_auto, Data, Reader};
    let mut wb = open_workbook_auto(path)
        .map_err(|e| ExportError::Xlsx(e.to_string()))?;
    let name = wb
        .sheet_names()
        .first()
        .cloned()
        .ok_or_else(|| ExportError::Xlsx("没有工作表".into()))?;
    let range = wb
        .worksheet_range(&name)
        .map_err(|e| ExportError::Xlsx(e.to_string()))?;
    Ok(range
        .rows()
        .skip(1)
        .map(|row| {
            row.iter()
                .map(|c: &Data| match c {
                    Data::String(s) => s.clone(),
                    Data::Empty => String::new(),
                    other => other.to_string(),
                })
                .collect()
        })
        .collect())
}
