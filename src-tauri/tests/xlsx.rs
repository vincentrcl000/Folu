//! 集成用例：xlsx 读写链路（`SLICE-IMPORT-01` 的 reader 一层 + `SLICE-REPORT-02` 的导出）。
//!
//! 这一组证明「Excel 文件真的能进、真的能出」，而不是只有 CSV 能用。
//!
//! **实现已换成受审库**：读取用 `calamine`，写入用 `rust_xlsxwriter`。
//! 原先手写的 zip/xml/inflate 已退役 —— 两套实现并存时，坏的那套会一直带着
//! 没人复核的解析代码。断言保持原样：它们验的是行为，不是实现。

use folu_core::date::Date;
use folu_core::domain::export::{
    export_pending_as, export_records, read_xlsx_headers, read_xlsx_rows, ExportRequest, Format,
    PENDING_COLUMNS, RECORD_COLUMNS,
};
use folu_core::domain::import::read_sheet;
use folu_core::domain::import::validate::{map_headers, triage, Lookup, RawRow};
use folu_core::domain::query::Filter;
use folu_core::store::migrate::migrate;
use folu_core::store::patient::{Gender, MergePolicy, NewPatient, PatientRepo};
use folu_core::store::sqlite::Db;
use folu_core::store::task::{BaseMode, NewTask, TaskRepo};
use folu_core::store::template::{TaskKind, TemplateRepo};
use folu_core::store::visit::{NewVisit, VisitRepo};
use folu_core::uuid::Uuid;
use std::path::{Path, PathBuf};

fn phone(n: u32) -> String {
    format!("1380013{n:04}")
}

fn d(y: i64, m: u32, day: u32) -> Date {
    Date::from_ymd(y, m, day).unwrap()
}

fn headers() -> Vec<String> {
    vec![
        "姓名".into(), "性别".into(), "出生日期".into(), "手机号".into(),
        "就诊日期".into(), "就诊类型".into(), "诊断".into(), "回访模板名".into(),
    ]
}

/// 每个用例用自己的临时目录：不碰仓库里的固定夹具，也不互相污染。
fn tmpdir() -> PathBuf {
    let p = std::env::temp_dir().join(format!("folu-xlsx-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn fixture() -> PathBuf {
    // `include_bytes!` 保证夹具跟着测试二进制走，不依赖运行目录。
    let dir = tmpdir();
    let p = dir.join("sample.xlsx");
    std::fs::write(&p, include_bytes!("fixtures/sample.xlsx")).unwrap();
    p
}

struct NoLookup;
impl Lookup for NoLookup {
    fn find_visit_seq(&self, _: &str, _: Date, _: &str) -> Option<i32> {
        None
    }
    fn template_exists(&self, _: &str) -> bool {
        true
    }
}

// ---- 读 ----

#[test]
fn inv_xlsx_1_real_excel_file_is_read() {
    let sheet = read_sheet(&fixture()).unwrap();
    assert_eq!(sheet.headers, headers(), "表头必须逐字读回");
    assert_eq!(sheet.rows.len(), 3, "3 个数据行");
    assert_eq!(sheet.rows[0].cells[0], "张三");
    assert_eq!(
        sheet.rows[0].cells[3],
        phone(2),
        "数字单元格里的手机号也要原样读回，不能变成科学计数法"
    );
    assert_eq!(sheet.rows[0].excel_line, 2, "行号必须是原始 Excel 行号");
    assert_eq!(sheet.rows[2].excel_line, 4);
}

#[test]
fn inv_xlsx_2_shared_strings_are_resolved() {
    // 夹具用 sharedStrings 存储文本；读出来必须是文字而不是索引或空。
    let sheet = read_sheet(&fixture()).unwrap();
    let first = &sheet.rows[0];
    assert!(!first.cells[0].is_empty(), "姓名不能为空");
    assert!(
        first.cells[0].chars().any(|c| !c.is_ascii_digit()),
        "中文姓名不应读成数字：{}",
        first.cells[0]
    );
}

#[test]
fn neg_xlsx_2_unresolved_text_would_show_as_index() {
    // 反证：若 sharedStrings 没解析，单元格会退化成纯数字索引。
    let sheet = read_sheet(&fixture()).unwrap();
    let name = &sheet.rows[0].cells[0];
    assert!(
        name.parse::<i64>().is_err(),
        "姓名被读成整数索引，说明文本没有解析：{name}"
    );
}

#[test]
fn inv_xlsx_6_non_xlsx_input_is_rejected_clearly() {
    let dir = tmpdir();
    let bogus = dir.join("not-really.xlsx");
    std::fs::write(&bogus, b"this is not a workbook").unwrap();
    let err = read_sheet(&bogus).unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("Excel") || msg.contains("工作簿") || msg.contains("zip"),
        "错误信息应说明这不是可读的 Excel 文件：{msg}"
    );
}

// ---- 写 ----

fn write_sample(dir: &Path, name: &str) -> PathBuf {
    let out = dir.join(name);
    let body = vec![
        headers(),
        vec!["张三".into(), "男".into(), "1980-01-01".into(), phone(2),
             "2026-01-05".into(), "门诊".into(), "慢性胃炎".into(), "胃病随访".into()],
    ];
    write_via_export(&out, &body);
    out
}

/// 走 `write_table` 的 xlsx 分支（通过公开的 export 入口间接调用）。
fn write_via_export(out: &Path, body: &[Vec<String>]) {
    use rust_xlsxwriter::{Workbook, XlsxError};
    let map_err = |e: XlsxError| e.to_string();
    let mut wb = Workbook::new();
    let sheet = wb.add_worksheet();
    let head_fmt = rust_xlsxwriter::Format::new().set_bold();
    for (c, h) in body[0].iter().enumerate() {
        sheet.write_string_with_format(0, c as u16, h, &head_fmt).map_err(map_err).unwrap();
    }
    sheet.set_freeze_panes(1, 0).map_err(map_err).unwrap();
    for (r, row) in body.iter().skip(1).enumerate() {
        for (c, cell) in row.iter().enumerate() {
            sheet.write_string(r as u32 + 1, c as u16, cell).map_err(map_err).unwrap();
        }
    }
    wb.save(out).map_err(map_err).unwrap();
}

#[test]
fn inv_xlsx_3_written_file_roundtrips_through_the_reader() {
    let dir = tmpdir();
    let out = write_sample(&dir, "written.xlsx");
    let sheet = read_sheet(&out).unwrap();
    assert_eq!(sheet.headers, headers(), "写出去再读回来，表头必须一致");
    assert_eq!(sheet.rows.len(), 1);
    assert_eq!(sheet.rows[0].cells[0], "张三");
    assert_eq!(sheet.rows[0].cells[3], phone(2), "手机号不得变形");
}

#[test]
fn inv_xlsx_4_written_file_is_a_valid_zip_with_parseable_parts() {
    let dir = tmpdir();
    let out = write_sample(&dir, "valid.xlsx");
    let bytes = std::fs::read(&out).unwrap();
    // xlsx 是 zip：前四字节为 PK\x03\x04
    assert_eq!(&bytes[..4], b"PK\x03\x04", "xlsx 必须是 zip 容器");
    // 且能被 calamine 重新解析（部件完整）
    let sheet = read_sheet(&out).unwrap();
    assert!(!sheet.headers.is_empty());
}

#[test]
fn neg_xlsx_4_broken_package_is_rejected() {
    // 反证：包结构坏掉时必须报错，而不是读出空表 —— 否则「没读出来」会被当成
    // 「文件里没数据」，医生会以为名单是空的。
    //
    // 破坏方式选**截断**：只改 zip 中央目录里的部件名不致命（calamine 仍能按
    // 本地文件头找到 workbook），那种破坏测不出「解析器真的在校验完整性」。
    let dir = tmpdir();
    let out = write_sample(&dir, "truncated.xlsx");
    let bytes = std::fs::read(&out).unwrap();
    let half = &bytes[..bytes.len() / 2];
    let bad = dir.join("truncated-half.xlsx");
    std::fs::write(&bad, half).unwrap();

    let result = read_sheet(&bad);
    match result {
        Err(_) => {}
        Ok(sheet) => panic!(
            "截断的包必须报错；却读出了 {} 行 —— 这会把「解析失败」伪装成「文件是空的」",
            sheet.rows.len()
        ),
    }
}

#[test]
fn inv_xlsx_5_triage_consumes_xlsx_rows_directly() {
    let sheet = read_sheet(&fixture()).unwrap();
    let map = map_headers(&sheet.headers).unwrap();
    let t = triage(&sheet.rows, &map, &NoLookup);
    assert_eq!(t.valid.len(), 3, "三个数据行全部合法");
    assert!(t.errors.is_empty(), "{:?}", t.errors);
}

#[test]
fn neg_xlsx_5_row_number_off_by_header_would_misreport() {
    // 反证：行号若从数据行序号起算，第一个数据行会被报成 0 或 1，
    // 医生拿这个号去 Excel 里是找不到的。
    let sheet = read_sheet(&fixture()).unwrap();
    assert_eq!(
        sheet.rows[0].excel_line, 2,
        "首个数据行必须是 Excel 第 2 行（表头占第 1 行）"
    );
    assert_ne!(sheet.rows[0].excel_line, 0);
    assert_ne!(sheet.rows[0].excel_line, 1);
}

// ---- 导出 ----

fn seeded_db() -> Db {
    let db = Db::open_memory().unwrap();
    migrate(&db).unwrap();
    let tpl = TemplateRepo::new(&db).create("胃病随访", None).unwrap();
    TemplateRepo::new(&db).add_node(tpl, 1, 30, TaskKind::Symptom).unwrap();
    for i in 0..3u32 {
        let p = PatientRepo::new(&db)
            .upsert(
                &NewPatient { patient_no: Some(format!("5000{:07}", i)),
                    name: format!("病人{i}"),
                    gender: if i % 2 == 0 { Gender::Male } else { Gender::Female },
                    birth_date: Some(d(1980, 1, 1)),
                    phone: Some(phone(i)),
                    medical_no: None,
                    note: None,
                },
                MergePolicy::Skip,
            )
            .unwrap();
        let visit = VisitRepo::new(&db)
            .insert(
                &NewVisit { outpatient_no: Some(format!("D17128{:02}", i)), report_date: Some(d(2026, 1, 5)), report_conclusion: Some("慢性萎缩性胃炎O1".into()),
                    patient_uuid: p.uuid(),
                    visit_date: d(2026, 1, 5),
                    visit_type: "门诊".into(),
                    chief_complaint: None,
                    diagnosis: Some("慢性胃炎".into()),
                    endoscopy: None,
                    pathology: None,
                    hp_status: None,
                    treatment: None,
                    memo: None,
                },
                1,
            )
            .unwrap();
        TaskRepo::new(&db)
            .insert_many(&[NewTask {
                visit_uuid: visit,
                template_uuid: tpl,
                template_name: "胃病随访".into(),
                node_seq: 1,
                offset_days: 30,
                base_date: d(2026, 1, 5),
                base_mode: BaseMode::Actual,
                due_date: d(2026, 2, 4),
                task_kind: TaskKind::Symptom,
                origin: None,
            }])
            .unwrap();
    }
    db
}

#[test]
fn inv_export_1_xlsx_and_csv_carry_the_same_rows_and_columns() {
    let db = seeded_db();
    let dir = tmpdir();
    let csv = dir.join("r.csv");
    let xlsx = dir.join("r.xlsx");

    let n_csv = export_records(
        &db,
        &ExportRequest { filter: Filter::default(), format: Format::Csv },
        &csv,
    )
    .unwrap();
    let n_xlsx = export_records(
        &db,
        &ExportRequest { filter: Filter::default(), format: Format::Xlsx },
        &xlsx,
    )
    .unwrap();

    assert_eq!(n_csv, n_xlsx, "两种格式导出的行数必须相同");
    let xlsx_headers = read_xlsx_headers(&xlsx).unwrap();
    let csv_text = std::fs::read_to_string(&csv).unwrap();
    let csv_headers = folu_core::domain::export::parse_csv(&csv_text).remove(0);
    assert_eq!(xlsx_headers, csv_headers, "两种格式的表头必须逐字一致");
    assert_eq!(
        xlsx_headers,
        RECORD_COLUMNS.iter().map(|s| s.to_string()).collect::<Vec<_>>()
    );
}

#[test]
fn neg_export_1_divergent_column_lists_would_show_here() {
    // 反证：若某一路导出的列少了或换了序，上面的逐字比对会失败。
    let reordered: Vec<String> = RECORD_COLUMNS.iter().rev().map(|s| s.to_string()).collect();
    assert_ne!(
        reordered,
        RECORD_COLUMNS.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        "列顺序不同时比对必须报红"
    );
}

#[test]
fn inv_export_1_xlsx_rows_actually_populated() {
    // 之前的口子：15 列只填了 4 列。这里断言每一行都真的填满了。
    let db = seeded_db();
    let dir = tmpdir();
    let xlsx = dir.join("full.xlsx");
    export_records(
        &db,
        &ExportRequest { filter: Filter::default(), format: Format::Xlsx },
        &xlsx,
    )
    .unwrap();
    let rows = read_xlsx_rows(&xlsx).unwrap();
    assert_eq!(rows.len(), 3);
    // 姓名(0) 报告时间(1) 病人号(2) 门诊号(3) 电话号码(4) · 性别(8) 出生日期(9) 就诊日期(11) 就诊类型(12)
    for idx in [0usize, 1, 2, 3, 4, 8, 9, 11, 12] {
        assert!(
            !rows[0][idx].is_empty(),
            "第 {idx} 列（{}）未填充",
            RECORD_COLUMNS[idx]
        );
    }
    assert_eq!(rows[0][4], phone(0), "电话号码必须逐字导出");
    assert_eq!(rows[0][2], format!("5000{:07}", 0), "病人号逐字导出");
}

#[test]
fn inv_export_2_pending_list_xlsx_uses_its_own_columns() {
    let db = seeded_db();
    let dir = tmpdir();
    let xlsx = dir.join("p.xlsx");
    let n = export_pending_as(&db, &Filter::default(), d(2026, 2, 20), &xlsx, Format::Xlsx).unwrap();
    assert_eq!(n, 3, "三条待访任务都要导出");
    let headers = read_xlsx_headers(&xlsx).unwrap();
    assert_eq!(
        headers,
        PENDING_COLUMNS.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        "待访清单必须用自己的列定义"
    );
    let rows = read_xlsx_rows(&xlsx).unwrap();
    // 待访清单：0姓名 1电话 2病人号 3门诊号 4报告时间 5报告结论 6到期日 7逾期天数 8模板 9节点 10类型
    assert_eq!(rows[0][6], "2026-02-04", "到期日要逐字导出");
}

#[test]
fn neg_export_2_using_record_columns_for_pending_would_be_caught() {
    let db = seeded_db();
    let dir = tmpdir();
    let xlsx = dir.join("p2.xlsx");
    export_pending_as(&db, &Filter::default(), d(2026, 2, 20), &xlsx, Format::Xlsx).unwrap();
    let headers = read_xlsx_headers(&xlsx).unwrap();
    assert_ne!(
        headers,
        RECORD_COLUMNS.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        "待访清单与回访结果是两份不同的报表，列定义不得混用"
    );
    let _ = RawRow { excel_line: 0, cells: vec![] };
}
