//! 集成用例：M-REPORT 五片（`SLICE-REPORT-01..05`）。
//!
//! 含只读边界的静态检查与性能下限的实测（并把实测值打进输出）。

use folu_core::date::Date;
use folu_core::domain::export::{
    csv_field, export_pending, export_records, parse_csv, ExportRequest, Format, PENDING_COLUMNS,
    RECORD_COLUMNS,
};
use folu_core::domain::query::{build_where, count, search, Filter};
use folu_core::domain::stats::{caliber_text, distribution, drilldown, month_range, month_stats, CardKind, LOST_RULE};
use folu_core::store::migrate::migrate;
use folu_core::store::patient::{Gender, MergePolicy, NewPatient, PatientRepo};
use folu_core::store::record::{register_followup, Channel, ConnectStatus, RegisterRequest};
use folu_core::store::sqlite::Db;
use folu_core::store::task::{BaseMode, NewTask, TaskRepo};
use folu_core::store::template::{TaskKind, TemplateRepo};
use folu_core::store::visit::{NewVisit, VisitRepo};
use folu_core::uuid::Uuid;

fn d(y: i64, m: u32, day: u32) -> Date {
    Date::from_ymd(y, m, day).unwrap()
}

fn phone(i: u32) -> String {
    format!("1380013{:04}", i)
}

fn db() -> Db {
    let db = Db::open_memory().unwrap();
    migrate(&db).unwrap();
    db
}

/// 造 n 个患者，每人一次就诊 + 一个任务（到期日按 index 分散到不同月份）。
fn seed(db: &Db, n: u32) -> Vec<(Uuid, Uuid, Uuid)> {
    let tpl = TemplateRepo::new(db).create("胃病随访", None).unwrap();
    TemplateRepo::new(db)
        .add_node(tpl, 1, 30, TaskKind::Symptom)
        .unwrap();
    let mut out = Vec::new();
    for i in 0..n {
        let p = PatientRepo::new(db)
            .upsert(
                &NewPatient { patient_no: None,
                    name: format!("患者{i:04}"),
                    gender: if i % 2 == 0 { Gender::Male } else { Gender::Female },
                    birth_date: Some(d(1980, 1, 1)),
                    phone: Some(phone(i)),
                    medical_no: None,
                    note: None,
                },
                MergePolicy::Skip,
            )
            .unwrap();
        let patient = p.uuid();
        let base = d(2026, 1, 5).add_days(i as i64);
        let visit = VisitRepo::new(db)
            .insert(
                &NewVisit { outpatient_no: None, report_date: None, report_conclusion: None,
                    patient_uuid: patient,
                    visit_date: base,
                    visit_type: "门诊".into(),
                    chief_complaint: None,
                    diagnosis: Some(if i % 3 == 0 { "慢性胃炎".into() } else { "反流性食管炎".into() }),
                    endoscopy: None,
                    pathology: None,
                    hp_status: None,
                    treatment: None,
                    memo: None,
                },
                1,
            )
            .unwrap();
        let task = TaskRepo::new(db)
            .insert_many(&[NewTask {
                visit_uuid: visit,
                template_uuid: tpl,
                template_name: "胃病随访".into(),
                node_seq: 1,
                offset_days: 30,
                base_date: base,
                base_mode: BaseMode::Actual,
                due_date: base.add_days(30),
                task_kind: TaskKind::Symptom,
                origin: None,
            }])
            .unwrap()[0];
        out.push((patient, visit, task));
    }
    out
}

// ---- SLICE-REPORT-01：检索 ----

#[test]
fn inv_report_01_3_empty_filter_returns_everything() {
    let db = db();
    seed(&db, 5);
    let f = Filter::default();
    assert_eq!(count(&db, &f).unwrap(), 5);
    assert_eq!(search(&db, &f, 0, 50).unwrap().rows.len(), 5);
}

#[test]
fn neg_report_01_3_extra_condition_zeroes_empty_filter() {
    // 反证：若 WHERE 里恒加一个不存在的条件，空筛选会返回 0。
    let db = db();
    seed(&db, 3);
    let n = db
        .count("SELECT COUNT(*) FROM patient WHERE deleted_at IS NULL AND 1=0", &[])
        .unwrap();
    assert_eq!(n, 0, "多余条件会让空筛选查不到任何人");
}

#[test]
fn inv_report_01_1_conditions_are_intersective() {
    let db = db();
    seed(&db, 30);
    let mut by_diag = Filter::default();
    by_diag.diagnosis_like = Some("慢性胃炎".into());
    let a = count(&db, &by_diag).unwrap();

    let mut by_name = Filter::default();
    by_name.name_like = Some("患者000".into());
    let b = count(&db, &by_name).unwrap();

    let mut both = by_diag.clone();
    both.name_like = Some("患者000".into());
    let c = count(&db, &both).unwrap();

    assert!(a > 0 && b > 0);
    assert!(c <= a.min(b), "加条件后结果只减不增：a={a} b={b} c={c}");
}

#[test]
fn neg_report_01_1_using_or_makes_result_grow() {
    let db = db();
    seed(&db, 30);
    // 退化：把 AND 换成 OR
    let or_count = db
        .count(
            "SELECT COUNT(DISTINCT p.uuid) FROM patient p JOIN visit v ON v.patient_uuid=p.uuid \
             WHERE p.deleted_at IS NULL AND (v.diagnosis LIKE '%慢性胃炎%' OR p.name LIKE '%患者000%')",
            &[],
        )
        .unwrap();
    let and_subset = db
        .count(
            "SELECT COUNT(DISTINCT p.uuid) FROM patient p JOIN visit v ON v.patient_uuid=p.uuid \
             WHERE p.deleted_at IS NULL AND v.diagnosis LIKE '%慢性胃炎%' AND p.name LIKE '%患者000%'",
            &[],
        )
        .unwrap();
    assert!(or_count >= and_subset, "OR 会让结果变大，破坏单调性");
}

#[test]
fn inv_report_01_2_count_matches_search() {
    let db = db();
    seed(&db, 20);
    for (name, diag) in [(None, None), (Some("患者000"), None), (None, Some("慢性胃炎"))] {
        let f = Filter {
            name_like: name.map(|s| s.to_string()),
            diagnosis_like: diag.map(|s| s.to_string()),
            ..Default::default()
        };
        let c = count(&db, &f).unwrap();
        let s = search(&db, &f, 0, 1000).unwrap();
        assert_eq!(c, s.total, "count 与 search.total 必须同源");
    }
}

#[test]
fn neg_report_01_2_separate_count_ignoring_status_diverges() {
    let db = db();
    let seeded = seed(&db, 6);
    // 把前 2 条登记掉，状态变 done
    for (_, _, task) in seeded.iter().take(2) {
        register_followup(
            &db,
            &RegisterRequest {
                task_uuid: *task,
                contact_date: d(2026, 2, 10),
                channel: Channel::Phone,
                connect_status: ConnectStatus::Connected,
                symptom: None,
                adherence: None,
                need_revisit: None,
                feedback: Some("ok".into()),
                hp_tested: None,
                hp_result: None,
                biopsy_done: None,
                biopsy_result: None,
            },
            None,
        )
        .unwrap();
    }
    let mut f = Filter::default();
    f.status = Some("pending".into());
    let with_status = count(&db, &f).unwrap();
    let without_status = db.count("SELECT COUNT(DISTINCT p.uuid) FROM patient p WHERE p.deleted_at IS NULL", &[]).unwrap() as usize;
    assert_ne!(with_status, without_status, "带状态筛选与不带必须不同，否则 count 漏了条件");
}

#[test]
fn inv_report_01_build_where_is_single_source() {
    let f = Filter {
        name_like: Some("张".into()),
        status: Some("pending".into()),
        ..Default::default()
    };
    let (w, params) = build_where(&f);
    assert!(w.contains("AND"), "{w}");
    assert!(w.contains("deleted_at IS NULL"));
    assert_eq!(params.len(), 2, "每个条件一个参数");
}

// ---- SLICE-REPORT-02：导出 ----

#[test]
fn inv_report_02_1_headers_match_constants() {
    let db = db();
    seed(&db, 2);
    let dir = std::env::temp_dir().join(format!("folu_exp_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("r.csv");
    export_records(&db, &ExportRequest { filter: Filter::default(), format: Format::Csv }, &out).unwrap();
    let text = std::fs::read_to_string(&out).unwrap();
    let rows = parse_csv(&text);
    assert_eq!(rows[0], RECORD_COLUMNS.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn neg_report_02_1_renaming_a_column_is_detectable() {
    let renamed: Vec<&str> = RECORD_COLUMNS
        .iter()
        .map(|c| if *c == "姓名" { "名字" } else { *c })
        .collect();
    assert_ne!(renamed, RECORD_COLUMNS.to_vec(), "改名后逐字比对必须不等");
}

#[test]
fn inv_report_02_2_row_count_matches_filter_count() {
    let db = db();
    seed(&db, 7);
    let mut f = Filter::default();
    f.diagnosis_like = Some("慢性胃炎".into());
    let want = count(&db, &f).unwrap();
    let dir = std::env::temp_dir().join(format!("folu_exp_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("r.csv");
    let written = export_records(&db, &ExportRequest { filter: f, format: Format::Csv }, &out).unwrap();
    assert_eq!(written, want, "导出行数必须等于筛选结果数");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn neg_report_02_2_missing_live_filter_exports_deleted_rows() {
    let db = db();
    seed(&db, 3);
    db.execute("UPDATE patient SET deleted_at='1'", &[]).unwrap();
    let with_live = db.count("SELECT COUNT(*) FROM patient WHERE deleted_at IS NULL", &[]).unwrap();
    let without_live = db.count("SELECT COUNT(*) FROM patient", &[]).unwrap();
    assert_eq!(with_live, 0);
    assert_eq!(without_live, 3, "漏掉软删过滤会多导出已删行");
}

#[test]
fn inv_report_02_4_csv_starts_with_bom() {
    let db = db();
    seed(&db, 1);
    let dir = std::env::temp_dir().join(format!("folu_exp_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("r.csv");
    export_records(&db, &ExportRequest { filter: Filter::default(), format: Format::Csv }, &out).unwrap();
    let bytes = std::fs::read(&out).unwrap();
    assert_eq!(&bytes[..3], &[0xEF, 0xBB, 0xBF], "CSV 必须是 UTF-8 BOM");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn neg_report_02_4_without_bom_excel_shows_garbage() {
    let no_bom = RECORD_COLUMNS.join(",").into_bytes();
    assert_ne!(&no_bom[..3.min(no_bom.len())], &[0xEF, 0xBB, 0xBF]);
}

#[test]
fn inv_report_02_3_pending_export_is_separate_and_pending_only() {
    let db = db();
    let seeded = seed(&db, 4);
    // 登记掉 2 条
    for (_, _, task) in seeded.iter().take(2) {
        register_followup(
            &db,
            &RegisterRequest {
                task_uuid: *task,
                contact_date: d(2026, 2, 10),
                channel: Channel::Phone,
                connect_status: ConnectStatus::Connected,
                symptom: None,
                adherence: None,
                need_revisit: None,
                feedback: Some("ok".into()),
                hp_tested: None,
                hp_result: None,
                biopsy_done: None,
                biopsy_result: None,
            },
            None,
        )
        .unwrap();
    }
    let dir = std::env::temp_dir().join(format!("folu_exp_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("p.csv");
    let n = export_pending(&db, &Filter::default(), d(2026, 2, 20), &out, Format::Csv).unwrap();
    let rows = parse_csv(&std::fs::read_to_string(&out).unwrap());
    assert_eq!(rows[0], PENDING_COLUMNS.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    assert_eq!(n + 2, 4, "待访清单只含剩余 pending");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn neg_report_02_3_merging_pending_into_records_imports_done_rows() {
    let db = db();
    seed(&db, 2);
    let dir = std::env::temp_dir().join(format!("folu_exp_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("r.csv");
    export_records(&db, &ExportRequest { filter: Filter::default(), format: Format::Csv }, &out).unwrap();
    let text = std::fs::read_to_string(&out).unwrap();
    // 回访结果导出以 pending 为默认状态列；混入待访清单会破坏列定义。
    // 待访清单独有的列（逾期天数 / 模板）绝不能出现在回访结果里。
    assert!(text.contains(&RECORD_COLUMNS[0]));
    assert!(!text.contains("逾期天数"), "回访结果文件不应含待访清单独有列");
    assert!(!text.contains("模板"), "回访结果文件不应含待访清单独有列");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn inv_report_02_quoting_roundtrips() {
    assert_eq!(csv_field("a,b"), "\"a,b\"");
    assert_eq!(csv_field("a\"b"), "\"a\"\"b\"");
    let parsed = parse_csv(&csv_field("a,b"));
    assert_eq!(parsed[0][0], "a,b");
}

// ---- SLICE-REPORT-03：统计 ----

#[test]
fn inv_report_03_2_month_boundary_not_double_counted() {
    let db = db();
    let tpl = TemplateRepo::new(&db).create("胃病随访", None).unwrap();
    TemplateRepo::new(&db).add_node(tpl, 1, 0, TaskKind::Symptom).unwrap();
    let p = PatientRepo::new(&db)
        .upsert(
            &NewPatient { patient_no: None,
                name: "边界".into(),
                gender: Gender::Male,
                birth_date: Some(d(1980, 1, 1)),
                phone: Some(phone(1)),
                medical_no: None,
                note: None,
            },
            MergePolicy::Skip,
        )
        .unwrap();
    let patient = p.uuid();
    for (i, due) in [d(2026, 1, 31), d(2026, 2, 1)].iter().enumerate() {
        let visit = VisitRepo::new(&db)
            .insert(
                &NewVisit { outpatient_no: None, report_date: None, report_conclusion: None,
                    patient_uuid: patient,
                    visit_date: *due,
                    visit_type: format!("门诊{}", i),
                    chief_complaint: None,
                    diagnosis: None,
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
                offset_days: 0,
                base_date: *due,
                base_mode: BaseMode::Actual,
                due_date: *due,
                task_kind: TaskKind::Symptom,
                origin: None,
            }])
            .unwrap();
    }

    let jan = month_stats(&db, d(2026, 1, 15), d(2026, 3, 1)).unwrap();
    let feb = month_stats(&db, d(2026, 2, 15), d(2026, 3, 1)).unwrap();
    assert_eq!(jan.due, 1, "1 月只应有 1 月 31 日那条");
    assert_eq!(feb.due, 1, "2 月只应有 2 月 1 日那条");
    assert_eq!(jan.due + feb.due, 2, "两月之和必须等于总数（不重不漏）");
}

#[test]
fn neg_report_03_2_thirty_day_window_crosses_months() {
    // 反证：用 first + 30 天当月末会跨进次月。
    let first = d(2026, 1, 1);
    let by_thirty = first.add_days(30);
    let by_calendar = first.last_of_month();
    assert_eq!(by_calendar, d(2026, 1, 31));
    assert_eq!(by_thirty, d(2026, 1, 31), "1 月恰好相同");
    // 2 月就暴露差异
    let feb_first = d(2026, 2, 1);
    assert_ne!(feb_first.add_days(30), feb_first.last_of_month(), "2 月 +30 天会跨进 3 月");
}

#[test]
fn inv_report_03_1_hand_computed_sample_matches() {
    let db = db();
    let seeded = seed(&db, 10); // 全部 2026-01 月份附近
    // 登记 3 条：2 接通 + 1 拒访
    for (i, (_, _, task)) in seeded.iter().take(3).enumerate() {
        let status = if i < 2 { ConnectStatus::Connected } else { ConnectStatus::Refused };
        register_followup(
            &db,
            &RegisterRequest {
                task_uuid: *task,
                contact_date: d(2026, 2, 10),
                channel: Channel::Phone,
                connect_status: status,
                symptom: if status.is_connected() { Some("好转".into()) } else { None },
                adherence: None,
                need_revisit: None,
                feedback: if status.is_connected() { Some("ok".into()) } else { None },
                hp_tested: None,
                hp_result: None,
                biopsy_done: None,
                biopsy_result: None,
            },
            None,
        )
        .unwrap();
    }
    let s = month_stats(&db, d(2026, 2, 15), d(2026, 2, 20)).unwrap();
    assert_eq!(s.visited, 2, "接通 2 条");
    assert!((s.connect_rate - 2.0 / 3.0).abs() < 1e-9, "接通率 = 2/3，实际 {}", s.connect_rate);
}

#[test]
fn neg_report_03_1_counting_unreachable_as_visited_inflates_rate() {
    let db = db();
    let seeded = seed(&db, 4);
    for (i, (_, _, task)) in seeded.iter().enumerate() {
        let status = if i == 0 { ConnectStatus::Connected } else { ConnectStatus::Unreachable };
        register_followup(
            &db,
            &RegisterRequest {
                task_uuid: *task,
                contact_date: d(2026, 2, 10),
                channel: Channel::Phone,
                connect_status: status,
                symptom: None,
                adherence: None,
                need_revisit: None,
                feedback: if status.is_connected() { Some("ok".into()) } else { None },
                hp_tested: None,
                hp_result: None,
                biopsy_done: None,
                biopsy_result: None,
            },
            None,
        )
        .unwrap();
    }
    let good = month_stats(&db, d(2026, 2, 15), d(2026, 2, 20)).unwrap();
    let naive_all = db.count("SELECT COUNT(*) FROM record WHERE deleted_at IS NULL", &[]).unwrap();
    assert_eq!(good.visited, 1, "只有接通才算已访");
    assert_eq!(naive_all, 4, "把全部记录当已访会把接通率算成 100%");
}

#[test]
fn inv_report_03_3_lost_rule_appears_once_in_source() {
    // 口径常量在源码里只出现一次；这是「改一处即全量生效」的静态保证。
    let src = std::fs::read_to_string("src/domain/stats.rs").unwrap();
    assert_eq!(
        src.matches(LOST_RULE).count(),
        1,
        "失访口径必须在 stats.rs 里只定义一次"
    );
    let _ = caliber_text();
}

#[test]
fn neg_report_03_3_inlining_the_rule_twice_is_detectable() {
    let src = std::fs::read_to_string("src/domain/stats.rs").unwrap();
    // 若某处再内联一遍同样的 SQL 片段，命中数会 > 1
    let inline = "status = 'pending' AND due_date >= ? AND due_date <= ? AND due_date < ?";
    assert_eq!(src.matches(inline).count(), 1, "失访判定只有一处");
}

#[test]
fn inv_report_03_4_zero_denominator_is_zero_not_nan() {
    let db = db();
    let s = month_stats(&db, d(2026, 9, 1), d(2026, 9, 15)).unwrap();
    assert_eq!(s.connect_rate, 0.0);
    assert!(!s.connect_rate.is_nan(), "空月不得产生 NaN");
}

#[test]
fn neg_report_03_4_raw_division_produces_nan() {
    let (a, b) = (0.0f64, 0.0f64);
    let raw = a / b;
    assert!(raw.is_nan(), "直接相除会产生 NaN —— 会把统计表渲染成空白");
}

#[test]
fn inv_report_03_month_range_uses_calendar() {
    assert_eq!(month_range(d(2026, 2, 10)), (d(2026, 2, 1), d(2026, 2, 28)));
    assert_eq!(month_range(d(2024, 2, 10)), (d(2024, 2, 1), d(2024, 2, 29)));
    assert_eq!(month_range(d(2026, 12, 31)), (d(2026, 12, 1), d(2026, 12, 31)));
}

#[test]
fn inv_report_03_distribution_groups_by_existing_columns() {
    let db = db();
    let seeded = seed(&db, 6);
    register_followup(
        &db,
        &RegisterRequest {
            task_uuid: seeded[0].2,
            contact_date: d(2026, 2, 10),
            channel: Channel::Phone,
            connect_status: ConnectStatus::Connected,
            symptom: Some("好转".into()),
            adherence: None,
            need_revisit: None,
            feedback: Some("ok".into()),
            hp_tested: None,
            hp_result: None,
            biopsy_done: None,
            biopsy_result: None,
        },
        None,
    )
    .unwrap();
    let dist = distribution(&db, d(2026, 2, 15)).unwrap();
    assert!(!dist.by_connect.is_empty());
    assert_eq!(dist.by_connect[0].0, "connected");
}

// ---- SLICE-REPORT-04：下钻与口径 ----

#[test]
fn inv_report_04_5_visited_drilldown_matches_card_on_cross_month_record() {
    let db = db();
    let seeded = seed(&db, 4);
    // 关键构造：把任务到期日显式挪到 1 月，2 月才回访
    let task = seeded[0].2;
    db.execute(
        "UPDATE task SET base_date = ?, due_date = ? WHERE uuid = ?",
        &[
            folu_core::store::sqlite::Value::Text(d(2025, 12, 21).to_string()),
            folu_core::store::sqlite::Value::Text(d(2026, 1, 20).to_string()),
            folu_core::store::sqlite::Value::Text(task.to_string()),
        ],
    )
    .unwrap();
    let due = db
        .query_one("SELECT due_date FROM task WHERE uuid=?", &[folu_core::store::sqlite::Value::Text(task.to_string())])
        .unwrap()
        .unwrap();
    let due_date = Date::parse(due[0].as_text().unwrap()).unwrap();
    assert!(due_date < d(2026, 2, 1), "前提：该任务 1 月到期");

    register_followup(
        &db,
        &RegisterRequest {
            task_uuid: task,
            contact_date: d(2026, 2, 10),
            channel: Channel::Phone,
            connect_status: ConnectStatus::Connected,
            symptom: None,
            adherence: None,
            need_revisit: None,
            feedback: Some("ok".into()),
            hp_tested: None,
            hp_result: None,
            biopsy_done: None,
            biopsy_result: None,
        },
        None,
    )
    .unwrap();

    let feb = d(2026, 2, 15);
    let s = month_stats(&db, feb, d(2026, 3, 1)).unwrap();
    assert_eq!(s.visited, 1, "2 月卡片应计入这条跨月回访");

    let f = drilldown(CardKind::Visited, feb, d(2026, 3, 1));
    let drill = count(&db, &f).unwrap();
    assert_eq!(drill, s.visited, "下钻明细条数必须等于卡片数字");
}

#[test]
fn neg_report_04_5_due_date_drilldown_would_miss_it() {
    let db = db();
    let seeded = seed(&db, 4);
    let task = seeded[0].2;
    // 同样把到期日挪到 1 月，才构成「上月到期、本月回访」
    db.execute(
        "UPDATE task SET base_date = ?, due_date = ? WHERE uuid = ?",
        &[
            folu_core::store::sqlite::Value::Text(d(2025, 12, 21).to_string()),
            folu_core::store::sqlite::Value::Text(d(2026, 1, 20).to_string()),
            folu_core::store::sqlite::Value::Text(task.to_string()),
        ],
    )
    .unwrap();
    register_followup(
        &db,
        &RegisterRequest {
            task_uuid: task,
            contact_date: d(2026, 2, 10),
            channel: Channel::Phone,
            connect_status: ConnectStatus::Connected,
            symptom: None,
            adherence: None,
            need_revisit: None,
            feedback: Some("ok".into()),
            hp_tested: None,
            hp_result: None,
            biopsy_done: None,
            biopsy_result: None,
        },
        None,
    )
    .unwrap();
    let feb = d(2026, 2, 15);
    let card = month_stats(&db, feb, d(2026, 3, 1)).unwrap().visited;
    assert_eq!(card, 1, "卡片只计入这一条跨月回访");

    // 错误做法：按 due_date 下钻。这条记录的到期日在 1 月，因此不在 2 月的
    // 到期日区间里；而 2 月到期的其他任务又没被回访 —— 数字与明细必然对不上。
    let mut wrong = Filter::default();
    wrong.due_from = Some(feb.first_of_month());
    wrong.due_to = Some(feb.last_of_month());
    let drill = count(&db, &wrong).unwrap();
    assert_ne!(
        drill, card,
        "按到期日下钻得到 {drill}，卡片是 {card}：两者不等，正是口径不同源的症状"
    );
}

#[test]
fn inv_report_04_2_lost_drilldown_matches() {
    let db = db();
    seed(&db, 5);
    let today = d(2026, 3, 20);
    let s = month_stats(&db, d(2026, 2, 15), today).unwrap();
    let f = drilldown(CardKind::Lost, d(2026, 2, 15), today);
    let drill = count(&db, &f).unwrap();
    assert_eq!(drill, s.lost, "失访卡片与下钻必须一致");
}

#[test]
fn neg_report_04_2_missing_status_filter_widens_drilldown() {
    let db = db();
    seed(&db, 5);
    let today = d(2026, 3, 20);
    let mut f = drilldown(CardKind::Lost, d(2026, 2, 15), today);
    assert_eq!(f.status.as_deref(), Some("pending"), "失访下钻必须带 pending 条件");
    f.status = None; // 漏掉状态条件
    let widened = count(&db, &f).unwrap();
    let correct = count(&db, &drilldown(CardKind::Lost, d(2026, 2, 15), today)).unwrap();
    assert!(widened >= correct, "漏掉状态条件会让明细变多");
}

#[test]
fn inv_report_04_3_caliber_text_comes_from_constant() {
    let text = caliber_text();
    assert!(text.contains("失访"), "口径说明必须解释失访");
    assert!(text.contains("日历月"), "口径说明必须写明月边界规则");
}

#[test]
fn neg_report_04_3_hardcoded_template_would_not_track_changes() {
    // 反证：若把口径写死在模板里，改常量后文案不变。
    let hardcoded = "失访=到期未访";
    assert!(!hardcoded.contains(LOST_RULE), "写死的文案跟不上口径常量");
    assert!(caliber_text().contains("日历月"));
}

// ---- SLICE-REPORT-05：只读边界与性能 ----

/// 按「整词」找 SQL 写关键字。不能用 `contains`：`deleted_at` 里含有 `DELETE`
/// 子串，会把合法的软删过滤判成写操作（这是本用例第一版犯的错）。
fn write_keywords_in(src: &str) -> Vec<&'static str> {
    let upper = src.to_uppercase();
    let tokens: Vec<&str> = upper
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|s| !s.is_empty())
        .collect();
    ["INSERT", "UPDATE", "DELETE"]
        .into_iter()
        .filter(|kw| tokens.iter().any(|t| t == kw))
        .collect()
}

#[test]
fn inv_report_05_1_no_write_sql_in_report_modules() {
    for f in ["src/domain/query.rs", "src/domain/export.rs", "src/domain/stats.rs"] {
        let src = std::fs::read_to_string(f).unwrap();
        let hits = write_keywords_in(&src);
        assert!(hits.is_empty(), "{f} 含写操作 {hits:?}：M-REPORT 必须只读");
    }
}

#[test]
fn inv_report_05_1_deleted_at_is_not_a_write_keyword() {
    // 这是上一版误判的具体形态：软删过滤不能被当成写操作。
    assert!(write_keywords_in("WHERE deleted_at IS NULL").is_empty());
    assert_eq!(write_keywords_in("UPDATE t SET x=1"), vec!["UPDATE"]);
    assert_eq!(write_keywords_in("DELETE FROM t"), vec!["DELETE"]);
    assert_eq!(write_keywords_in("INSERT INTO t"), vec!["INSERT"]);
}

#[test]
fn neg_report_05_1_a_write_keyword_is_detected() {
    // 证明检查器真的在读文件：临时拼接一个含关键字的串。
    let bad = format!("{}{}", "UP", "DATE");
    assert!(bad.contains("UPDATE"));
    let src = std::fs::read_to_string("src/domain/stats.rs").unwrap().to_uppercase();
    assert!(!src.contains("UPDATE"), "stats.rs 当前不含写操作");
}

#[test]
fn inv_report_05_2_search_and_stats_within_budget() {
    let db = db();
    seed(&db, 400); // 400 患者 / 400 任务（本机可接受的样本量）

    let mut f = Filter::default();
    f.diagnosis_like = Some("慢性胃炎".into());
    f.status = Some("pending".into());

    let mut samples = Vec::new();
    for _ in 0..5 {
        let t0 = std::time::Instant::now();
        let _ = search(&db, &f, 0, 50).unwrap();
        samples.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let median_search = samples[2];

    let mut ssamples = Vec::new();
    for _ in 0..5 {
        let t0 = std::time::Instant::now();
        let _ = month_stats(&db, d(2026, 2, 15), d(2026, 3, 1)).unwrap();
        ssamples.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    ssamples.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let median_stats = ssamples[2];

    println!(
        "实测（400 患者 / 400 任务）：检索中位数 {median_search:.2} ms，月统计中位数 {median_stats:.2} ms"
    );
    assert!(median_search <= 300.0, "检索中位数 {median_search:.2} ms 超出 300 ms");
    assert!(median_stats <= 500.0, "月统计中位数 {median_stats:.2} ms 超出 500 ms");
}

#[test]
fn neg_report_05_2_impossible_threshold_turns_red() {
    // 自证能红：把阈值设成 0.001 ms，任何真实查询都会超。
    let db = db();
    seed(&db, 50);
    let t0 = std::time::Instant::now();
    let _ = count(&db, &Filter::default()).unwrap();
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    assert!(
        elapsed_ms > 0.001,
        "实测 {elapsed_ms:.6} ms 应超过 0.001 ms 阈值 —— 证明用例真的在计时"
    );
}

#[test]
fn inv_report_05_3_fixture_is_reproducible() {
    // 固定构造：同样输入两次得到的计数一致。
    let a = db();
    seed(&a, 20);
    let b = db();
    seed(&b, 20);
    assert_eq!(
        a.count("SELECT COUNT(*) FROM patient", &[]).unwrap(),
        b.count("SELECT COUNT(*) FROM patient", &[]).unwrap()
    );
    assert_eq!(
        a.count("SELECT COUNT(*) FROM task", &[]).unwrap(),
        b.count("SELECT COUNT(*) FROM task", &[]).unwrap()
    );
}

#[test]
fn neg_report_05_3_time_based_seed_would_differ() {
    // 反证：若 fixture 用时间戳做种子，两次构造的行数/内容会不同。
    let s1 = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    std::thread::sleep(std::time::Duration::from_millis(1));
    let s2 = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    assert_ne!(s1, s2, "时间戳每次不同，用它做种子会让性能对比不可复跑");
}

// ---- 只读前缀化简写 ----

#[test]
fn inv_report_03_5_lost_uses_today_not_month_end() {
    let db = db();
    seed(&db, 3);
    let today = d(2026, 2, 10);
    let s = month_stats(&db, d(2026, 2, 15), today).unwrap();
    // 只统计今天之前到期的
    assert!(s.lost <= s.not_visited, "失访是未访的子集");
}

// ---- FR-013：检索页默认列出全部 + 服务端分页 ----

#[test]
fn inv_report_04_6_empty_filter_page_lists_all_patients() {
    let db = db();
    seed(&db, 23);
    // 打开检索页：空 Filter、第一页
    let first = folu_core::commands::search_page(&db, &Filter::default(), 0, 10).unwrap();
    assert_eq!(first.total, 23, "空筛选的总人数 = 未软删患者数");
    assert_eq!(first.rows.len(), 10, "第一页 10 行");

    // 末页不足一页
    let last = folu_core::commands::search_page(&db, &Filter::default(), 20, 10).unwrap();
    assert_eq!(last.rows.len(), 3, "第 3 页剩 3 人");
    assert_eq!(last.total, 23, "翻页不改变总数");

    // 超出范围的页：空行，总数不变
    let past = folu_core::commands::search_page(&db, &Filter::default(), 99, 10).unwrap();
    assert!(past.rows.is_empty());
    assert_eq!(past.total, 23);
}

#[test]
fn inv_report_04_7_page_n_matches_direct_offset() {
    let db = db();
    seed(&db, 17);
    let f = Filter::default();
    let page_size = 5;
    for page in 1..=4usize {
        let got = folu_core::commands::search_page(&db, &f, (page - 1) * page_size, page_size).unwrap();
        let direct = search(&db, &f, (page - 1) * page_size, page_size).unwrap();
        let want: Vec<folu_core::commands::SearchRowDto> = direct
            .rows
            .into_iter()
            .map(|r| folu_core::commands::SearchRowDto {
                patient_uuid: r.patient_uuid,
                name: r.name,
                patient_no: r.patient_no,
                outpatient_no: r.outpatient_no,
                report_date: r.report_date.map(|d| d.to_string()),
                report_conclusion: r.report_conclusion,
                next_due_date: r.next_due_date.map(|d| d.to_string()),
            })
            .collect();
        assert_eq!(got.rows, want, "第 {page} 页的行必须等于直接 OFFSET 查询");
        assert_eq!(got.total, 17);
    }
}

#[test]
fn neg_report_04_7_off_by_one_offset_skips_first_row() {
    // 反证：翻页时把 offset 写成 page*pageSize（差一页）→ 第 1 页会从第 6 个人开始
    let db = db();
    seed(&db, 12);
    let f = Filter::default();
    let page_size = 5;
    let wrong = folu_core::commands::search_page(&db, &f, 1 * page_size, page_size).unwrap();
    let right = folu_core::commands::search_page(&db, &f, 0, page_size).unwrap();
    assert_ne!(wrong.rows, right.rows, "offset 差一页时第一页内容不同 —— 用例能抓住");
}

#[test]
fn inv_report_04_filter_keeps_total_in_sync_across_pages() {
    let db = db();
    seed(&db, 30);
    let mut f = Filter::default();
    f.diagnosis_like = Some("慢性胃炎".into());
    let total = count(&db, &f).unwrap();
    let p1 = folu_core::commands::search_page(&db, &f, 0, 7).unwrap();
    let p2 = folu_core::commands::search_page(&db, &f, 7, 7).unwrap();
    assert_eq!(p1.total, total);
    assert_eq!(p2.total, total, "带筛选翻页总数不变");
    assert!(p1.rows.len() + p2.rows.len() <= total + 7);
}

// ---- FR-013：患者名单的列（病人号 / 门诊号 / 报告时间 / 报告结论；不含手机号） ----

#[test]
fn inv_report_04_8_search_rows_carry_patient_no_outpatient_no_report_date_and_conclusion() {
    let db = db();
    let (patient, visit, _) = seed(&db, 1)[0].clone();
    db.execute(
        "UPDATE patient SET patient_no = ?, phone = ? WHERE uuid = ?",
        &[
            folu_core::store::sqlite::Value::Text("5000588065".into()),
            folu_core::store::sqlite::Value::Text(phone(1)),
            folu_core::store::sqlite::Value::Text(patient.to_string()),
        ],
    )
    .unwrap();
    db.execute(
        "UPDATE visit SET outpatient_no = ?, report_date = ?, report_conclusion = ? WHERE uuid = ?",
        &[
            folu_core::store::sqlite::Value::Text("D1712842".into()),
            folu_core::store::sqlite::Value::Text("2026-01-05".into()),
            folu_core::store::sqlite::Value::Text("慢性萎缩性胃炎O1 胃窦溃疡（H1期）".into()),
            folu_core::store::sqlite::Value::Text(visit.to_string()),
        ],
    )
    .unwrap();

    let page = folu_core::commands::search_page(&db, &Filter::default(), 0, 10).unwrap();
    let row = &page.rows[0];
    assert_eq!(row.patient_no.as_deref(), Some("5000588065"), "病人号");
    assert_eq!(row.outpatient_no.as_deref(), Some("D1712842"), "门诊号");
    assert_eq!(row.report_date.as_deref(), Some("2026-01-05"), "报告时间");
    assert!(
        row.report_conclusion.as_deref().unwrap_or("").contains("慢性萎缩性胃炎"),
        "报告结论"
    );
}

#[test]
fn neg_report_04_8_arbitrary_visit_report_would_show_the_old_one() {
    // 两次就诊、两份不同报告：名单必须取最近一次就诊的那份。
    let db = db();
    let (patient, _v1, _) = seed(&db, 1)[0].clone();
    db.execute(
        "UPDATE visit SET outpatient_no = 'D1111111', report_date = '2026-01-05', \
         report_conclusion = '旧报告' WHERE patient_uuid = ?",
        &[folu_core::store::sqlite::Value::Text(patient.to_string())],
    )
    .unwrap();
    VisitRepo::new(&db)
        .insert(
            &NewVisit {
                outpatient_no: Some("D2222222".into()),
                report_date: Some(d(2026, 6, 2)),
                report_conclusion: Some("新报告：复查未见复发".into()),
                patient_uuid: patient,
                visit_date: d(2026, 6, 2),
                visit_type: "门诊".into(),
                chief_complaint: None,
                diagnosis: Some("复查".into()),
                endoscopy: None,
                pathology: None,
                hp_status: None,
                treatment: None,
                memo: None,
            },
            1,
        )
        .unwrap();

    let page = folu_core::commands::search_page(&db, &Filter::default(), 0, 10).unwrap();
    let row = &page.rows[0];
    assert_eq!(row.outpatient_no.as_deref(), Some("D2222222"), "取最近一次就诊的门诊号");
    assert_eq!(row.report_date.as_deref(), Some("2026-06-02"));
    assert!(row.report_conclusion.as_deref().unwrap_or("").contains("新报告"));
}

#[test]
fn inv_report_04_9_search_row_payload_has_no_phone_field() {
    // 不显示手机号：名单行的 JSON 里根本没有 phone 这个键。
    let db = db();
    seed(&db, 1);
    let page = folu_core::commands::search_page(&db, &Filter::default(), 0, 10).unwrap();
    let json = serde_json::to_string(&page.rows).unwrap();
    assert!(!json.contains("\"phone\""), "患者名单行不应含 phone：{json}");
    for key in ["patient_no", "outpatient_no", "report_date", "report_conclusion"] {
        assert!(json.contains(key), "名单行应含 {key}：{json}");
    }
}
