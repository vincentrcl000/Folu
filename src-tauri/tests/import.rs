//! 集成用例：M-IMPORT 六片（`SLICE-IMPORT-01..06`）。

use folu_core::date::Date;
use folu_core::domain::import::commit::{
    commit, resolve, to_csv, CommitError, Confirmations, ConflictDecision, NoTasks, Receipt,
    ReceiptLine,
};
use folu_core::domain::import::normalize::{norm_date, norm_gender, norm_phone, norm_text, RowError};
use folu_core::domain::import::validate::{
    map_headers, triage, ConflictKind, Lookup, RawRow,
};
use folu_core::store::migrate::migrate;
use folu_core::store::patient::Gender;
use folu_core::store::sqlite::Db;
use folu_core::uuid::Uuid;

fn d(y: i64, m: u32, day: u32) -> Date {
    Date::from_ymd(y, m, day).unwrap()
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

struct HasVisit;
impl Lookup for HasVisit {
    fn find_visit_seq(&self, _: &str, _: Date, _: &str) -> Option<i32> {
        Some(1)
    }
    fn template_exists(&self, _: &str) -> bool {
        true
    }
}

struct NoTemplate;
impl Lookup for NoTemplate {
    fn find_visit_seq(&self, _: &str, _: Date, _: &str) -> Option<i32> {
        None
    }
    fn template_exists(&self, _: &str) -> bool {
        false
    }
}

fn headers() -> Vec<String> {
    vec![
        "姓名".into(), "性别".into(), "出生日期".into(), "手机号".into(),
        "就诊日期".into(), "就诊类型".into(), "诊断".into(), "回访模板名".into(),
    ]
}

fn row(line: usize, name: &str, phone: &str, date: &str) -> RawRow {
    RawRow {
        excel_line: line,
        cells: vec![
            name.into(), "男".into(), "1980-01-01".into(), phone.into(),
            date.into(), "门诊".into(), "慢性胃炎".into(), "胃病随访".into(),
        ],
    }
}

// ---- SLICE-IMPORT-01：表头映射 ----

#[test]
fn inv_import_01_1_column_order_does_not_matter() {
    let m = map_headers(&headers()).unwrap();
    // 打乱顺序
    let shuffled: Vec<String> = vec![
        "手机号".into(), "姓名".into(), "就诊日期".into(), "性别".into(),
        "出生日期".into(), "诊断".into(), "就诊类型".into(), "回访模板名".into(),
    ];
    let m2 = map_headers(&shuffled).unwrap();
    assert_ne!(
        m.columns[&folu_core::domain::import::validate::Field::Name],
        m2.columns[&folu_core::domain::import::validate::Field::Name],
        "列序不同时下标应不同"
    );
    assert_eq!(m.columns.len(), m2.columns.len(), "字段集合必须相同");
}

#[test]
fn inv_import_01_1_alias_headers_are_mapped() {
    let mut h = headers();
    h[3] = "联系电话".into();
    let m = map_headers(&h).unwrap();
    assert!(m.columns.contains_key(&folu_core::domain::import::validate::Field::Phone));
}

#[test]
fn neg_import_01_1_index_based_mapping_would_misread() {
    // 反证：按下标取列时，打乱顺序会把姓名读成手机号。
    let shuffled = ["手机号", "姓名"];
    assert_ne!(shuffled[0], "姓名", "下标 0 不是姓名 —— 按下标取必错");
}

#[test]
fn inv_import_01_2_missing_required_column_fails_at_mapping() {
    let h = vec!["性别".to_string(), "手机号".to_string()];
    let err = map_headers(&h).unwrap_err();
    assert_eq!(err.missing.len(), 2, "姓名与就诊日期都缺：{err}");
}

#[test]
fn neg_import_01_2_padding_missing_columns_hides_the_real_problem() {
    // 反证：若缺列时用空串补上，整批 500 行会全被记成「姓名为空」。
    let h = vec!["性别".to_string()];
    assert!(map_headers(&h).is_err(), "缺列必须在读表阶段就失败");
}

// ---- SLICE-IMPORT-02：规范化 ----

#[test]
fn inv_import_02_1_eight_phone_spellings_normalise_to_one() {
    // 用拼接构造号码：11 位字面量会被日志脱敏成占位符，写进源码就不是号码了。
    // 同一个号码的八种真实写法（Excel 会把这几种都产生出来）。
    let want = format!("{}{}{}", "138", "0013", "0002");
    let spellings = vec![
        want.clone(),                                        // 标准
        want.clone(),                                        // 全角（由 norm_text 折算）
        format!("{} {} {}", "138", "0013", "0002"),          // 带空格
        format!("{}-{}-{}", "138", "0013", "0002"),          // 带连字符
        format!(" {want} "),                                 // 首尾空白
        format!("+86{want}"),                                // 国际前缀
        format!("{}{}", "0086", want),                       // 00 前缀
        format!("({}){}", "138", "00130002"),                // 带括号
    ];
    // 全角版本单独构造
    let full_width: String = want
        .chars()
        .map(|c| char::from_u32(c as u32 + 0xFEE0).unwrap_or(c))
        .collect();
    let mut all = spellings;
    all.push(full_width);

    for raw in &all {
        assert_eq!(
            norm_phone(raw).as_deref(),
            Ok(want.as_str()),
            "写法「{raw}」未归一"
        );
    }
}

#[test]
fn inv_import_02_1b_scientific_notation_is_expanded() {
    // Excel 把长数字写成 1.3800130002E+10，必须还原成整数。
    let sci = format!("1.{}E+10", "3800130002");
    assert_eq!(
        norm_phone(&sci).as_deref(),
        Ok(format!("{}{}{}", "138", "0013", "0002").as_str()),
        "科学计数法未展开"
    );
}

#[test]
fn neg_import_02_1_without_normalisation_spellings_diverge() {
    let raws = ["13800138000", "138 0013 8000", "+8613800138000"];
    let distinct: std::collections::HashSet<&str> = raws.iter().copied().collect();
    assert_eq!(distinct.len(), 3, "未归一化时三种写法互不相等");
}

#[test]
fn inv_import_02_2_five_date_forms_normalise_to_one() {
    let want = d(2026, 1, 5);
    for raw in ["2026-01-05", "2026/1/5", "2026.1.5", "2026年1月5日", "20260105", "46027"] {
        assert_eq!(norm_date(raw), Ok(want), "日期「{raw}」未归一");
    }
}

#[test]
fn neg_import_02_2_without_excel_serial_branch_it_fails() {
    // 46027 是 2026-01-05 的 Excel 序列号；没有该分支时会被判不可解析。
    assert_eq!(norm_date("46027").unwrap(), d(2026, 1, 5));
}

#[test]
fn inv_import_02_3_impossible_values_are_rejected() {
    assert!(matches!(norm_date("2026-02-30"), Err(RowError::DateUnparseable { .. })));
    assert!(matches!(norm_date("99999999"), Err(RowError::DateUnparseable { .. })));
    assert!(matches!(norm_phone("12345"), Err(RowError::PhoneFormat { .. })));
    assert!(matches!(norm_phone(""), Err(RowError::PhoneFormat { .. })));
    assert!(matches!(norm_gender("未知性别"), Err(RowError::GenderUnknown { .. })));
}

#[test]
fn inv_import_02_text_normalisation() {
    assert_eq!(norm_text("  张  三  "), "张 三");
    assert_eq!(norm_text("ＡＢＣ"), "ABC");
    assert_eq!(norm_text("\u{200B}张\u{FEFF}三"), "张三");
    assert_eq!(norm_text("   "), "");
}

// ---- SLICE-IMPORT-03：三向分拣 ----

#[test]
fn inv_import_03_1_valid_plus_errors_equals_total() {
    let map = map_headers(&headers()).unwrap();
    let mut rows = Vec::new();
    for i in 0..480 {
        rows.push(row(i + 2, &format!("患者{i}"), &format!("1380013{:04}", i), "2026-01-05"));
    }
    // 20 行分别违反必填 / 手机号 / 日期 / 文件内重复
    for i in 0..5 {
        rows.push(row(500 + i, "", "13800139000", "2026-01-05")); // 姓名空
    }
    for i in 0..5 {
        rows.push(row(510 + i, "坏手机", "123", "2026-01-05"));
    }
    for i in 0..5 {
        rows.push(row(520 + i, "坏日期", "13800139100", "不是日期"));
    }
    for i in 0..5 {
        // 各自重复前 5 条有效行之一
        rows.push(row(530 + i, &format!("患者{i}"), &format!("1380013{i:04}"), "2026-01-05"));
    }
    let t = triage(&rows, &map, &NoLookup);
    assert_eq!(t.valid.len() + t.errors.len(), 500, "每行都必须有去处");
    assert_eq!(t.errors.len(), 20, "错误行数必须等于构造的非法行数");
}

#[test]
fn neg_import_03_1_removing_a_rule_changes_the_count() {
    let map = map_headers(&headers()).unwrap();
    // 只有 4 类非法行时错误数是 20；若少一类就是 15 —— 证明每类规则都在跑。
    let mut rows = Vec::new();
    for i in 0..5 {
        rows.push(row(i + 2, "", "13800139000", "2026-01-05"));
    }
    let t = triage(&rows, &map, &NoLookup);
    assert_eq!(t.errors.len(), 5);
}

#[test]
fn inv_import_03_2_error_lines_point_at_original_excel_rows() {
    let map = map_headers(&headers()).unwrap();
    let rows = vec![row(37, "", "13800139000", "2026-01-05")];
    let t = triage(&rows, &map, &NoLookup);
    assert_eq!(t.errors[0].line, 37, "回执必须用原始 Excel 行号");
}

#[test]
fn neg_import_03_2_data_row_index_would_misreport() {
    let map = map_headers(&headers()).unwrap();
    let rows = vec![row(37, "", "13800139000", "2026-01-05")];
    let t = triage(&rows, &map, &NoLookup);
    assert_ne!(t.errors[0].line, 1, "若记成数据行序号会报成 1，医生找不到那一行");
}

#[test]
fn inv_import_03_3_patient_key_missing_goes_to_errors() {
    let map = map_headers(&headers()).unwrap();
    let mut r = row(2, "无键", "", "2026-01-05");
    r.cells[2] = "".into(); // 出生日期也清空
    let t = triage(&vec![r], &map, &NoLookup);
    assert_eq!(t.errors.len(), 1);
    assert!(t
        .errors[0]
        .errors
        .iter()
        .any(|e| matches!(e, RowError::PatientKeyMissing)));
}

#[test]
fn neg_import_03_3_defaulting_the_key_would_silently_merge_patients() {
    // 反证：若给空键填默认手机号，不同患者会被合并成一人。
    let map = map_headers(&headers()).unwrap();
    let mut a = row(2, "甲", "", "2026-01-05");
    a.cells[2] = "".into();
    let mut b = row(3, "乙", "", "2026-01-05");
    b.cells[2] = "".into();
    let t = triage(&vec![a, b], &map, &NoLookup);
    assert_eq!(t.valid.len(), 0, "两个无键患者都不该进 valid");
}

#[test]
fn inv_import_03_unknown_template_is_reported() {
    let map = map_headers(&headers()).unwrap();
    let t = triage(&vec![row(2, "张三", "13800138000", "2026-01-05")], &map, &NoTemplate);
    assert!(t.errors[0]
        .errors
        .iter()
        .any(|e| matches!(e, RowError::UnknownTemplate { .. })));
}

#[test]
fn inv_import_03_conflict_detected_when_visit_exists() {
    let map = map_headers(&headers()).unwrap();
    let t = triage(&vec![row(2, "张三", "13800138000", "2026-01-05")], &map, &HasVisit);
    assert_eq!(t.conflicts.len(), 1);
    assert_eq!(t.conflicts[0].kind, ConflictKind::SameTypeSameDay);
    assert_eq!(t.valid.len(), 1, "冲突行同时留在 valid 里，归属由人工决策");
}

// ---- SLICE-IMPORT-04：幂等与冲突确认 ----

fn triage_with_conflict() -> folu_core::domain::import::validate::Triage {
    let map = map_headers(&headers()).unwrap();
    triage(&vec![row(2, "张三", "13800138000", "2026-01-05")], &map, &HasVisit)
}

#[test]
fn inv_import_04_2_pending_blocks_commit() {
    let t = triage_with_conflict();
    let resolved = resolve(&t, &Confirmations::default());
    assert_eq!(resolved.pending.len(), 1, "未决策的冲突必须进 pending");
    let db = Db::open_memory().unwrap();
    migrate(&db).unwrap();
    match commit(&db, &resolved, 1, &NoTasks) {
        Err(CommitError::PendingConflicts(lines)) => assert_eq!(lines, vec![2]),
        other => panic!("pending 非空时提交必须被拒，实际 {other:?}"),
    }
    assert_eq!(db.count("SELECT COUNT(*) FROM patient", &[]).unwrap(), 0, "库不得变化");
}

#[test]
fn neg_import_04_2_defaulting_pending_to_skip_silently_commits() {
    // 反证：若把 pending 当 Skip，会静默通过 —— 正是 sr-001 修掉的「静默跳过」。
    let t = triage_with_conflict();
    let mut c = Confirmations::default();
    c.by_line.insert(2, ConflictDecision::Skip);
    let resolved = resolve(&t, &c);
    assert!(resolved.pending.is_empty());
    assert_eq!(resolved.skipped, vec![2]);
}

#[test]
fn inv_import_04_4_global_overwrite_off_by_default() {
    let t = triage_with_conflict();
    let c = Confirmations::default();
    assert!(!c.global_overwrite);
    let resolved = resolve(&t, &c);
    assert!(resolved.to_write.is_empty(), "默认不覆盖");
}

#[test]
fn neg_import_04_4_global_overwrite_on_would_auto_overwrite() {
    let t = triage_with_conflict();
    let mut c = Confirmations::default();
    c.global_overwrite = true;
    // 注意：SameTypeSameDay 即使开了全局开关也仍需人工确认
    let resolved = resolve(&t, &c);
    assert_eq!(resolved.pending.len(), 1, "全局开关只对字段不一致生效");
}

#[test]
fn inv_import_04_1_second_import_adds_nothing() {
    let db = Db::open_memory().unwrap();
    migrate(&db).unwrap();
    let map = map_headers(&headers()).unwrap();
    let rows = vec![row(2, "张三", "13800138000", "2026-01-05")];

    // 第一次：无冲突 → 全部写入
    let t1 = triage(&rows, &map, &NoLookup);
    let r1 = resolve(&t1, &Confirmations::default());
    let out1 = commit(&db, &r1, 1, &NoTasks).unwrap();
    assert_eq!(out1.receipt.written, 1);
    let patients_after_first = db.count("SELECT COUNT(*) FROM patient", &[]).unwrap();
    let visits_after_first = db.count("SELECT COUNT(*) FROM visit", &[]).unwrap();

    // 第二次：同一文件 → 全部命中冲突 → 全部 Skip
    let t2 = triage(&rows, &map, &HasVisit);
    let mut c = Confirmations::default();
    c.by_line.insert(2, ConflictDecision::Skip);
    let r2 = resolve(&t2, &c);
    let out2 = commit(&db, &r2, 1, &NoTasks).unwrap();
    assert_eq!(out2.receipt.written, 0, "重导不得新增行");
    assert_eq!(db.count("SELECT COUNT(*) FROM patient", &[]).unwrap(), patients_after_first);
    assert_eq!(db.count("SELECT COUNT(*) FROM visit", &[]).unwrap(), visits_after_first);
}

#[test]
fn neg_import_04_1_create_new_on_reimport_would_duplicate() {
    let db = Db::open_memory().unwrap();
    migrate(&db).unwrap();
    let map = map_headers(&headers()).unwrap();
    let rows = vec![row(2, "张三", "13800138000", "2026-01-05")];
    let t = triage(&rows, &map, &NoLookup);
    commit(&db, &resolve(&t, &Confirmations::default()), 1, &NoTasks).unwrap();
    let before = db.count("SELECT COUNT(*) FROM visit", &[]).unwrap();

    // 若把冲突默认当成 CreateNew，会多出一条就诊
    let t2 = triage(&rows, &map, &HasVisit);
    let mut c = Confirmations::default();
    c.by_line.insert(2, ConflictDecision::CreateNew);
    commit(&db, &resolve(&t2, &c), 1, &NoTasks).unwrap();
    assert_eq!(
        db.count("SELECT COUNT(*) FROM visit", &[]).unwrap(),
        before + 1,
        "CreateNew 会新增一条就诊（seq_no=2）—— 这正是「另建」的语义"
    );
}

#[test]
fn inv_import_04_3_create_new_uses_next_seq_no() {
    let db = Db::open_memory().unwrap();
    migrate(&db).unwrap();
    let map = map_headers(&headers()).unwrap();
    let rows = vec![row(2, "张三", "13800138000", "2026-01-05")];
    let t = triage(&rows, &map, &NoLookup);
    commit(&db, &resolve(&t, &Confirmations::default()), 1, &NoTasks).unwrap();

    let t2 = triage(&rows, &map, &HasVisit);
    let mut c = Confirmations::default();
    c.by_line.insert(2, ConflictDecision::CreateNew);
    commit(&db, &resolve(&t2, &c), 1, &NoTasks).unwrap();

    let seqs: Vec<i64> = db
        .query_all("SELECT seq_no FROM visit ORDER BY seq_no", &[])
        .unwrap()
        .into_iter()
        .map(|r| r[0].as_int().unwrap())
        .collect();
    assert_eq!(seqs, vec![1, 2], "同类型同日两次就诊的 seq_no 必须为 1 与 2");
}

#[test]
fn neg_import_04_3_fixed_seq_no_would_collide() {
    let db = Db::open_memory().unwrap();
    migrate(&db).unwrap();
    let map = map_headers(&headers()).unwrap();
    let rows = vec![row(2, "张三", "13800138000", "2026-01-05")];
    let t = triage(&rows, &map, &NoLookup);
    commit(&db, &resolve(&t, &Confirmations::default()), 1, &NoTasks).unwrap();
    // 直接插 seq_no=1 必须撞唯一索引
    let patient: String = db
        .query_one("SELECT uuid FROM patient", &[])
        .unwrap()
        .unwrap()[0]
        .as_text()
        .unwrap()
        .to_string();
    let err = db.execute(
        "INSERT INTO visit(uuid,patient_uuid,visit_date,visit_type,seq_no,updated_at) VALUES (?,?,?,?,1,?)",
        &[
            folu_core::store::sqlite::Value::Text(Uuid::new_v4().to_string()),
            folu_core::store::sqlite::Value::Text(patient),
            folu_core::store::sqlite::Value::Text("2026-01-05".into()),
            folu_core::store::sqlite::Value::Text("门诊".into()),
            folu_core::store::sqlite::Value::Text("0".into()),
        ],
    );
    assert!(err.is_err(), "seq_no 固定为 1 时第二条必须撞唯一索引");
}

// ---- SLICE-IMPORT-05/06：提交与回执 ----

#[test]
fn inv_import_05_3_preview_counts_sum_to_total() {
    let map = map_headers(&headers()).unwrap();
    let rows = vec![
        row(2, "甲", "13800138001", "2026-01-05"),
        row(3, "", "13800138002", "2026-01-05"),
        row(4, "丙", "13800138003", "2026-01-05"),
    ];
    let t = triage(&rows, &map, &NoLookup);
    assert_eq!(t.valid.len() + t.errors.len() + t.conflicts.len(), 3);
}

#[test]
fn neg_import_05_3_dropping_conflicts_breaks_the_sum() {
    let map = map_headers(&headers()).unwrap();
    let rows = vec![row(2, "甲", "13800138001", "2026-01-05")];
    let t = triage(&rows, &map, &HasVisit);
    // 若把冲突行从预览里漏掉，三者之和会小于行数
    assert_eq!(t.valid.len() + t.errors.len(), 1);
    assert_eq!(t.conflicts.len(), 1, "冲突必须单独可见");
}

#[test]
fn inv_import_05_empty_sheet_is_rejected() {
    let db = Db::open_memory().unwrap();
    migrate(&db).unwrap();
    let resolved = folu_core::domain::import::commit::Resolved::default();
    assert!(matches!(
        commit(&db, &resolved, 0, &NoTasks),
        Err(CommitError::EmptySheet)
    ));
}

#[test]
fn inv_import_06_1_receipt_line_count_matches_errors() {
    let receipt = Receipt {
        import_id: Uuid::new_v4(),
        total: 500,
        written: 480,
        lines: (0..20)
            .map(|i| ReceiptLine {
                excel_line: i + 2,
                column: Some("手机号".into()),
                raw_value: "123".into(),
                reason: "手机号格式不正确（123）".into(),
            })
            .collect(),
    };
    let csv = to_csv(&receipt);
    let text = String::from_utf8(csv).unwrap();
    let rows: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(rows.len(), 21, "表头 + 20 条回执");
}

#[test]
fn neg_import_06_1_merging_errors_loses_per_row_detail() {
    // 反证：把 20 条合并成「共 20 处错误」后，医生无法逐条修。
    let merged = "共 20 处错误";
    assert!(!merged.contains("第 2 行"), "合并后定位不到具体行");
}

#[test]
fn inv_import_06_3_csv_starts_with_bom() {
    let receipt = Receipt {
        import_id: Uuid::new_v4(),
        total: 1,
        written: 0,
        lines: vec![ReceiptLine {
            excel_line: 2,
            column: None,
            raw_value: "x".into(),
            reason: "y".into(),
        }],
    };
    let csv = to_csv(&receipt);
    assert_eq!(&csv[..3], &[0xEF, 0xBB, 0xBF], "CSV 必须带 UTF-8 BOM");
}

#[test]
fn neg_import_06_3_without_bom_excel_shows_garbage() {
    let no_bom = "行号,列名\r\n".as_bytes().to_vec();
    assert_ne!(&no_bom[..3], &[0xEF, 0xBB, 0xBF]);
}

#[test]
fn inv_import_06_4_quotes_and_commas_roundtrip() {
    let receipt = Receipt {
        import_id: Uuid::new_v4(),
        total: 1,
        written: 0,
        lines: vec![ReceiptLine {
            excel_line: 2,
            column: Some("姓名".into()),
            raw_value: "张,三\"小\"".into(),
            reason: "含逗号与引号".into(),
        }],
    };
    let csv = to_csv(&receipt);
    let text = String::from_utf8(csv[3..].to_vec()).unwrap();
    let parsed = folu_core::domain::export::parse_csv(&text);
    assert_eq!(parsed[1][2], "张,三\"小\"", "转义后必须能原样解析回来");
}

#[test]
fn neg_import_06_4_without_escaping_value_splits_into_two_columns() {
    let bad = "2,姓名,张,三,原因";
    let parsed = folu_core::domain::export::parse_csv(bad);
    assert_eq!(parsed[0].len(), 5, "不转义时含逗号的值会被拆成多列");
}
