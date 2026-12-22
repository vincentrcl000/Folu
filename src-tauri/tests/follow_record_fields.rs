//! 集成用例：`SLICE-FOLLOW-08` 回访登记新增 Hp 检测与病检两项。
//!
//! 覆盖 §9.8 的 `INV-SLICE-FOLLOW-08-1..7` 与对应 `NEG-`：
//! 是否查 Hp / 是否病检 的取值依赖校验、非接通守卫、最小两格保存、
//! 导出列顺序与取值映射、schema v3 迁移与旧数据保全、时间线摘要。

use folu_core::commands::{patient_timeline, register_followup as register_uc, RegisterInput};
use folu_core::date::Date;
use folu_core::domain::export::{export_records, parse_csv, ExportRequest, Format, RECORD_COLUMNS};
use folu_core::domain::followup::{editable_fields, validate, DraftError, RecordDraft};
use folu_core::domain::query::Filter;
use folu_core::store::migrate::migrate;
use folu_core::store::patient::{Gender, MergePolicy, NewPatient, PatientRepo};
use folu_core::store::record::{
    register_followup, Channel, ConnectStatus, HpResult, RegisterRequest,
};
use folu_core::store::sqlite::{Db, Value};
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

/// 建一个患者 + 一次就诊 + 模板 + `n_tasks` 个任务（间隔 30 天）。
fn seed_with_tasks(db: &Db, n_tasks: usize, base: Date) -> (Uuid, Uuid, Uuid, Vec<Uuid>) {
    let p = PatientRepo::new(db)
        .upsert(
            &NewPatient {
                patient_no: None,
                name: "张三".into(),
                gender: Gender::Male,
                birth_date: Some(d(1980, 1, 1)),
                phone: Some(phone(1)),
                medical_no: None,
                note: None,
            },
            MergePolicy::Skip,
        )
        .unwrap();
    let patient_uuid = p.uuid();
    let visit_uuid = VisitRepo::new(db)
        .insert(
            &NewVisit {
                outpatient_no: None,
                report_date: None,
                report_conclusion: None,
                patient_uuid,
                visit_date: base,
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
    let tpl = TemplateRepo::new(db).create("胃病随访", None).unwrap();
    let mut tasks = Vec::new();
    for i in 0..n_tasks {
        let seq = (i + 1) as i32;
        TemplateRepo::new(db)
            .add_node(tpl, seq, 30 * seq, TaskKind::Symptom)
            .unwrap();
        tasks.push(NewTask {
            visit_uuid,
            template_uuid: tpl,
            template_name: "胃病随访".into(),
            node_seq: seq,
            offset_days: 30 * seq,
            base_date: base,
            base_mode: BaseMode::Actual,
            due_date: base.add_days((30 * seq) as i64),
            task_kind: TaskKind::Symptom,
            origin: None,
        });
    }
    let uuids = TaskRepo::new(db).insert_many(&tasks).unwrap();
    (patient_uuid, visit_uuid, tpl, uuids)
}

fn draft(task: Uuid, status: ConnectStatus) -> RecordDraft {
    RecordDraft {
        task_uuid: task,
        contact_date: d(2026, 4, 5),
        channel: Channel::Phone,
        connect_status: status,
        symptom: None,
        adherence: None,
        need_revisit: None,
        feedback: if status.is_connected() {
            Some("继续观察".into())
        } else {
            None
        },
        hp_tested: None,
        hp_result: None,
        biopsy_done: None,
        biopsy_result: None,
        next_visit: None,
    }
}

fn input(task: Uuid, feedback: &str) -> RegisterInput {
    RegisterInput {
        task_uuid: task.to_string(),
        contact_date: "2026-02-04".into(),
        status: "connected".into(),
        channel: "phone".into(),
        symptom: None,
        adherence: None,
        need_revisit: None,
        feedback: Some(feedback.into()),
        hp_tested: None,
        hp_result: None,
        biopsy_done: None,
        biopsy_result: None,
        next_visit: None,
        end_after_visit: false,
        base_mode: "actual".into(),
    }
}

fn record_cols(db: &Db, record_uuid: impl std::fmt::Display) -> (Option<i64>, Option<String>, Option<i64>, Option<String>) {
    let row = db
        .query_one(
            "SELECT hp_tested, hp_result, biopsy_done, biopsy_result FROM record WHERE uuid = ?",
            &[Value::Text(record_uuid.to_string())],
        )
        .unwrap()
        .unwrap();
    (
        row[0].as_int(),
        row[1].as_text().map(|s| s.to_string()),
        row[2].as_int(),
        row[3].as_text().map(|s| s.to_string()),
    )
}

// ---- INV / NEG-SLICE-FOLLOW-08-1：查 Hp 是 → 必选结果 ----

#[test]
fn inv_08_1_hp_yes_requires_result() {
    let db = db();
    let (_, _, _, tasks) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    let mut dr = draft(tasks[0], ConnectStatus::Connected);
    dr.hp_tested = Some(true);
    assert_eq!(validate(&dr, d(2026, 4, 5)), Err(DraftError::HpResultRequired));
    dr.hp_result = Some(HpResult::Positive);
    assert!(validate(&dr, d(2026, 4, 5)).is_ok());

    let mut inp = input(tasks[0], "继续观察");
    inp.hp_tested = Some(true);
    inp.hp_result = Some("positive".into());
    let out = register_uc(&db, &inp, d(2026, 4, 5)).unwrap();
    assert_eq!(
        record_cols(&db, &out.record_uuid),
        (Some(1), Some("positive".into()), None, None)
    );
}

#[test]
fn neg_08_1_dirty_hp_row_without_required_rule() {
    // 反证：若去掉「是 → 必须选结果」这条校验，store 层会照单写下
    // hp_tested=1 且 hp_result=NULL 的脏行 —— 说明 validate 是唯一屏障。
    let db = db();
    let (_, _, _, tasks) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    let req = RegisterRequest {
        task_uuid: tasks[0],
        contact_date: d(2026, 2, 4),
        channel: Channel::Phone,
        connect_status: ConnectStatus::Connected,
        symptom: None,
        adherence: None,
        need_revisit: None,
        feedback: Some("继续观察".into()),
        hp_tested: Some(true),
        hp_result: None,
        biopsy_done: None,
        biopsy_result: None,
    };
    let out = register_followup(&db, &req, None).unwrap();
    assert_eq!(record_cols(&db, &out.record_uuid).0, Some(1));
    assert_eq!(record_cols(&db, &out.record_uuid).1, None, "绕过校验就会留下脏行");
}

// ---- INV / NEG-SLICE-FOLLOW-08-2：病检是 → 结果必填，否则 NULL ----

#[test]
fn inv_08_2_biopsy_yes_requires_nonempty_result() {
    let db = db();
    let (_, _, _, tasks) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    let mut dr = draft(tasks[0], ConnectStatus::Connected);
    dr.biopsy_done = Some(true);
    assert_eq!(validate(&dr, d(2026, 4, 5)), Err(DraftError::BiopsyResultRequired));
    dr.biopsy_result = Some("   ".into());
    assert_eq!(validate(&dr, d(2026, 4, 5)), Err(DraftError::BiopsyResultRequired));
    dr.biopsy_result = Some("  慢性萎缩性胃炎 ".into());
    assert!(validate(&dr, d(2026, 4, 5)).is_ok());

    let mut inp = input(tasks[0], "继续观察");
    inp.biopsy_done = Some(true);
    inp.biopsy_result = Some("  慢性萎缩性胃炎 ".into());
    let out = register_uc(&db, &inp, d(2026, 4, 5)).unwrap();
    assert_eq!(
        record_cols(&db, &out.record_uuid),
        (None, None, Some(1), Some("慢性萎缩性胃炎".into()))
    );
}

#[test]
fn neg_08_2_empty_biopsy_result_creates_blank_row() {
    // 反证：若允许「是 + 空结果」，库里会出现 biopsy_done=1 但结果为空的行。
    let db = db();
    let (_, _, _, tasks) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    let req = RegisterRequest {
        task_uuid: tasks[0],
        contact_date: d(2026, 2, 4),
        channel: Channel::Phone,
        connect_status: ConnectStatus::Connected,
        symptom: None,
        adherence: None,
        need_revisit: None,
        feedback: Some("继续观察".into()),
        hp_tested: None,
        hp_result: None,
        biopsy_done: Some(true),
        biopsy_result: Some("".into()),
    };
    let out = register_followup(&db, &req, None).unwrap();
    let cols = record_cols(&db, &out.record_uuid);
    assert_eq!(cols.2, Some(1));
    assert_eq!(cols.3, None, "绕过校验就会留下「是但空结果」的脏行");
}

// ---- INV / NEG-SLICE-FOLLOW-08-3：否或未填 → 不得带结果 ----

#[test]
fn inv_08_3_result_without_yes_is_rejected() {
    let mut dr = draft(Uuid::new_v4(), ConnectStatus::Connected);
    dr.hp_tested = Some(false);
    dr.hp_result = Some(HpResult::Positive);
    assert_eq!(validate(&dr, d(2026, 4, 5)), Err(DraftError::HpResultNotApplicable));
    dr.hp_tested = None;
    assert_eq!(validate(&dr, d(2026, 4, 5)), Err(DraftError::HpResultNotApplicable));

    let mut dr2 = draft(Uuid::new_v4(), ConnectStatus::Connected);
    dr2.biopsy_done = Some(false);
    dr2.biopsy_result = Some("阳性".into());
    assert_eq!(validate(&dr2, d(2026, 4, 5)), Err(DraftError::BiopsyResultNotApplicable));
    dr2.biopsy_done = None;
    assert_eq!(validate(&dr2, d(2026, 4, 5)), Err(DraftError::BiopsyResultNotApplicable));
}

#[test]
fn neg_08_3_dirty_no_with_result_would_be_written() {
    // 反证：去掉反向依赖检查后，store 层会写入「没查却阳性 / 没病检却有结果」。
    let db = db();
    let (_, _, _, tasks) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    let req = RegisterRequest {
        task_uuid: tasks[0],
        contact_date: d(2026, 2, 4),
        channel: Channel::Phone,
        connect_status: ConnectStatus::Connected,
        symptom: None,
        adherence: None,
        need_revisit: None,
        feedback: Some("继续观察".into()),
        hp_tested: Some(false),
        hp_result: Some(HpResult::Positive),
        biopsy_done: None,
        biopsy_result: Some("有些结果".into()),
    };
    let out = register_followup(&db, &req, None).unwrap();
    assert_eq!(
        record_cols(&db, &out.record_uuid),
        (Some(0), Some("positive".into()), None, Some("有些结果".into()))
    );
}

// ---- INV / NEG-SLICE-FOLLOW-08-4：非接通守卫覆盖四项 ----

#[test]
fn inv_08_4_non_connected_rejects_new_clinical_fields() {
    for s in [ConnectStatus::Unreachable, ConnectStatus::WrongNumber, ConnectStatus::Refused] {
        assert!(editable_fields(s).is_empty());
    }
    let mut dr = draft(Uuid::new_v4(), ConnectStatus::Unreachable);
    dr.hp_tested = Some(true);
    assert_eq!(
        validate(&dr, d(2026, 4, 5)),
        Err(DraftError::ClinicalFieldsNotApplicable)
    );
    let mut dr = draft(Uuid::new_v4(), ConnectStatus::Refused);
    dr.biopsy_result = Some("x".into());
    assert_eq!(
        validate(&dr, d(2026, 4, 5)),
        Err(DraftError::ClinicalFieldsNotApplicable)
    );
}

#[test]
fn neg_08_4_store_guard_covers_new_fields() {
    let db = db();
    let (_, _, _, tasks) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    let req = RegisterRequest {
        task_uuid: tasks[0],
        contact_date: d(2026, 2, 4),
        channel: Channel::Phone,
        connect_status: ConnectStatus::Unreachable,
        symptom: None,
        adherence: None,
        need_revisit: None,
        feedback: None,
        hp_tested: Some(true),
        hp_result: None,
        biopsy_done: None,
        biopsy_result: None,
    };
    assert_eq!(
        register_followup(&db, &req, None).unwrap_err().to_string(),
        "未接通/号码错误/拒访不应带临床字段：这些字段会让失访率统计失真"
    );
}

// ---- INV / NEG-SLICE-FOLLOW-08-5：四项全空仍可只填两格保存 ----

#[test]
fn inv_08_5_two_fields_still_save_with_all_four_null() {
    let db = db();
    let (_, _, _, tasks) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    let out = register_uc(&db, &input(tasks[0], "只说一句"), d(2026, 4, 5)).unwrap();
    assert_eq!(record_cols(&db, &out.record_uuid), (None, None, None, None));
}

#[test]
fn neg_08_5_making_any_new_field_required_breaks_two_field_save() {
    let dr = draft(Uuid::new_v4(), ConnectStatus::Connected);
    assert!(
        validate(&dr, d(2026, 4, 5)).is_ok(),
        "四项全空必须合法 —— 改成必填就会拒掉两格草稿"
    );
}

// ---- INV / NEG-SLICE-FOLLOW-08-6：导出列与取值 ----

#[test]
fn inv_08_6_export_columns_appended_and_values_mapped() {
    let db = db();
    let (_, _, _, tasks) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    let mut inp = input(tasks[0], "继续观察");
    inp.hp_tested = Some(true);
    inp.hp_result = Some("negative".into());
    inp.biopsy_done = Some(true);
    inp.biopsy_result = Some("慢性浅表性胃炎".into());
    register_uc(&db, &inp, d(2026, 4, 5)).unwrap();

    let out = std::env::temp_dir().join(format!("folu-hp-{}.csv", Uuid::new_v4()));
    export_records(
        &db,
        &ExportRequest { filter: Filter::default(), format: Format::Csv },
        &out,
    )
    .unwrap();
    let text = std::fs::read_to_string(&out).unwrap();
    let _ = std::fs::remove_file(&out);
    let rows = parse_csv(&text);

    assert_eq!(rows[0], RECORD_COLUMNS.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    assert_eq!(
        &rows[0][..18],
        &[
            "姓名", "报告时间", "病人号", "门诊号", "电话号码", "回访时间", "回访反馈",
            "报告结论", "性别", "出生日期", "病历号", "就诊日期", "就诊类型", "回访方式",
            "接通状态", "症状", "用药依从", "需复诊"
        ]
    );
    assert_eq!(&rows[0][18..22], &["是否查Hp", "Hp结果", "是否病检", "病检结果"]);
    assert_eq!(&rows[1][18..22], &["是", "阴性", "是", "慢性浅表性胃炎"]);
}

#[test]
fn neg_08_6_reordering_new_columns_breaks_the_first_eight_guard() {
    // 反证：把新列插到前 18 列之间，会破坏前 8 列真表对齐。
    let mut reordered: Vec<&str> = RECORD_COLUMNS.to_vec();
    let hp = reordered.remove(18);
    reordered.insert(6, hp);
    assert_ne!(reordered, RECORD_COLUMNS.to_vec());
    let true_sheet_prefix = ["姓名", "报告时间", "病人号", "门诊号", "电话号码", "回访时间", "回访反馈", "报告结论"];
    assert_ne!(&reordered[..8], &true_sheet_prefix[..]);
}

// ---- INV / NEG-SLICE-FOLLOW-08-7：schema v3 迁移 ----

#[test]
fn inv_08_7_v2_database_upgrades_to_v3_preserving_rows() {
    use folu_core::store::schema::{MIGRATIONS, SCHEMA_VERSION};
    let db = Db::open_memory().unwrap();
    db.exec_batch(MIGRATIONS[0].1).unwrap();
    db.exec_batch(MIGRATIONS[1].1).unwrap();
    db.exec_batch("PRAGMA user_version = 2;").unwrap();
    db.exec_batch("PRAGMA foreign_keys = OFF;").unwrap();
    // 老库里的一条 record（v2 列：… feedback …）
    db.execute(
        "INSERT INTO record(uuid, task_uuid, contact_date, channel, connect_status, feedback, updated_at) \
         VALUES (?,?,?,?,?,?,?)",
        &[
            Value::Text("old-record".into()),
            Value::Text("old-task".into()),
            Value::Text("2026-01-10".into()),
            Value::Text("phone".into()),
            Value::Text("connected".into()),
            Value::Text("旧反馈".into()),
            Value::Text("0".into()),
        ],
    )
    .unwrap();

    migrate(&db).unwrap();
    assert_eq!(db.count("PRAGMA user_version", &[]).unwrap() as i32, SCHEMA_VERSION);

    let cols: Vec<String> = db
        .query_all("PRAGMA table_info(record)", &[])
        .unwrap()
        .into_iter()
        .filter_map(|r| r[1].as_text().map(|s| s.to_string()))
        .collect();
    for c in ["hp_tested", "hp_result", "biopsy_done", "biopsy_result"] {
        assert!(cols.contains(&c.to_string()), "v3 后缺列 {c}：{cols:?}");
    }
    let row = db
        .query_one(
            "SELECT feedback, hp_tested, hp_result, biopsy_done, biopsy_result FROM record WHERE uuid='old-record'",
            &[],
        )
        .unwrap()
        .unwrap();
    assert_eq!(row[0].as_text(), Some("旧反馈"));
    assert!(row[1].as_int().is_none() && row[2].as_text().is_none());
    assert!(row[3].as_int().is_none() && row[4].as_text().is_none());
}

#[test]
fn neg_08_7_v3_migration_missing_a_column_fails_the_upgrade() {
    use folu_core::store::schema::MIGRATION_0003;
    for c in ["hp_tested", "hp_result", "biopsy_done", "biopsy_result"] {
        assert!(
            MIGRATION_0003.contains(&format!("ADD COLUMN {c}")),
            "v3 迁移缺少 {c} 列"
        );
    }
    assert_eq!(MIGRATION_0003.matches("ADD COLUMN").count(), 4);
}

// ---- 时间线摘要 ----

#[test]
fn timeline_summary_includes_hp_and_biopsy_segments() {
    let db = db();
    let (patient, _, _, tasks) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    let mut inp = input(tasks[0], "继续观察");
    inp.hp_tested = Some(true);
    inp.hp_result = Some("positive".into());
    inp.biopsy_done = Some(false);
    register_uc(&db, &inp, d(2026, 4, 5)).unwrap();
    let tl = patient_timeline(&db, &patient.to_string()).unwrap();
    let rec = tl.entries.iter().find(|e| e.kind == "record").unwrap();
    assert!(rec.summary.contains("查Hp：是（阳性）"), "摘要：{}", rec.summary);
    assert!(rec.summary.contains("病检：否"), "摘要：{}", rec.summary);
}
