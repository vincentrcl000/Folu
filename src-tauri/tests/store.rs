//! 集成用例：M-STORE 五片（`SLICE-STORE-01..05`）。
//!
//! 每个用例对应 detailed.md 里的一条 INV 或 NEG。NEG 用例故意构造「实现退化后
//! 会通过」的输入 —— 它们与 INV 成对，缺一不可。

use folu_core::date::Date;
use folu_core::store::backup::{clear_all_data, create_backup, restore_backup, BackupError};
use folu_core::store::migrate::{all_counts, business_counts, columns_of, existing_tables, migrate};
use folu_core::store::patient::{Gender, MergePolicy, NewPatient, PatientError, PatientRepo, UpsertOutcome};
use folu_core::store::record::{
    register_followup, register_followup_with_fault, Channel, ConnectStatus, RecordError, RegisterRequest,
};
use folu_core::store::schema::{BUSINESS_TABLES, SCHEMA_VERSION, TABLES};
use folu_core::store::sqlite::{Db, Value};
use folu_core::store::task::{BaseMode, NewTask, TaskRepo, TaskStatus};
use folu_core::store::template::{TaskKind, TemplateRepo};
use folu_core::store::visit::{NewVisit, VisitRepo};
use folu_core::uuid::Uuid;

fn db() -> Db {
    let db = Db::open_memory().unwrap();
    migrate(&db).unwrap();
    db
}

fn patient(name: &str, phone: &str) -> NewPatient {
    NewPatient { patient_no: None,
        name: name.into(),
        gender: Gender::Male,
        birth_date: Some(Date::from_ymd(1980, 1, 1).unwrap()),
        phone: Some(phone.into()),
        medical_no: None,
        note: None,
    }
}

/// 建一个患者 + 一次就诊 + 一个模板节点 + 一个任务，返回 (patient, visit, template, task)。
fn seed(db: &Db) -> (Uuid, Uuid, Uuid, Uuid) {
    let p = PatientRepo::new(db).upsert(&patient("张三", "13800138000"), MergePolicy::Skip).unwrap();
    let patient_uuid = p.uuid();
    let visit_uuid = VisitRepo::new(db)
        .insert(
            &NewVisit { outpatient_no: None, report_date: None, report_conclusion: None,
                patient_uuid,
                visit_date: Date::from_ymd(2026, 1, 5).unwrap(),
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
    TemplateRepo::new(db)
        .add_node(tpl, 1, 90, TaskKind::Symptom)
        .unwrap();
    let task_uuid = TaskRepo::new(db)
        .insert_many(&[NewTask {
            visit_uuid,
            template_uuid: tpl,
            template_name: "胃病随访".into(),
            node_seq: 1,
            offset_days: 90,
            base_date: Date::from_ymd(2026, 1, 5).unwrap(),
            base_mode: BaseMode::Actual,
            due_date: Date::from_ymd(2026, 4, 5).unwrap(),
            task_kind: TaskKind::Symptom,
            origin: None,
        }])
        .unwrap()[0];
    (patient_uuid, visit_uuid, tpl, task_uuid)
}

// ---- SLICE-STORE-01：schema 与迁移 ----

#[test]
fn inv_store_01_1_all_eight_tables_exist_and_version_matches() {
    let db = db();
    let mut tables = existing_tables(&db).unwrap();
    tables.sort();
    let mut want: Vec<String> = TABLES.iter().map(|s| s.to_string()).collect();
    want.sort();
    assert_eq!(tables, want, "表集合必须与 architecture#data-model 逐字一致");
    assert_eq!(db.count("PRAGMA user_version", &[]).unwrap() as i32, SCHEMA_VERSION);
}

#[test]
fn inv_store_01_1_columns_match_design() {
    let db = db();
    let visit_cols = columns_of(&db, "visit").unwrap();
    assert!(visit_cols.contains(&"seq_no".to_string()), "visit 必须有 seq_no：{visit_cols:?}");
    let task_cols = columns_of(&db, "task").unwrap();
    for c in ["base_date", "offset_days", "base_mode", "due_date", "origin"] {
        assert!(task_cols.contains(&c.to_string()), "task 缺 {c}");
    }
}

#[test]
fn neg_store_01_1_broken_migration_rolls_back_entirely() {
    // 模拟「迁移脚本有错」：直接在空库上跑一条会失败的 DDL，并确认没有任何表残留。
    let db = Db::open_memory().unwrap();
    db.exec_batch("BEGIN IMMEDIATE;").unwrap();
    let err = db.exec_batch("CREATE TABLE patient (x TEXT); CREATE TABLE patient (y TEXT);");
    assert!(err.is_err(), "重名 DDL 必须失败");
    db.exec_batch("ROLLBACK;").unwrap();
    assert_eq!(db.count("PRAGMA user_version", &[]).unwrap(), 0);
    assert!(existing_tables(&db).unwrap().is_empty(), "回滚后不得残留任何表");
}

#[test]
fn inv_store_01_2_migrate_is_idempotent() {
    let db = db();
    let before = existing_tables(&db).unwrap();
    migrate(&db).unwrap();
    migrate(&db).unwrap();
    assert_eq!(existing_tables(&db).unwrap(), before, "重复迁移必须是 no-op");
}

// ---- SLICE-STORE-02：patient / visit ----

#[test]
fn inv_store_02_1_patient_key_missing_is_rejected() {
    let db = db();
    let mut p = patient("李四", "13900139000");
    p.phone = None;
    p.birth_date = None;
    match PatientRepo::new(&db).upsert(&p, MergePolicy::Skip) {
        Err(PatientError::KeyMissing) => {}
        other => panic!("手机号与生日皆空必须被拒，实际 {other:?}"),
    }
}

#[test]
fn neg_store_02_1_raw_insert_bypasses_index_so_app_check_is_required() {
    // 部分索引的 WHERE 子句让 (NULL, NULL) 行根本不进索引 ——
    // 所以「两者皆空」只能靠 upsert 的前置校验兜住，不能指望数据库。
    let db = db();
    db.execute(
        "INSERT INTO patient(uuid,name,gender,birth_date,phone,updated_at) VALUES (?,?,?,?,?,?)",
        &[
            Value::Text(Uuid::new_v4().to_string()),
            Value::Text("无键".into()),
            Value::Text("未知".into()),
            Value::Null,
            Value::Null,
            Value::Text("0".into()),
        ],
    )
    .expect("部分索引不会拦住 NULL/NULL，这正是必须做应用层校验的原因");
    assert_eq!(db.count("SELECT COUNT(*) FROM patient", &[]).unwrap(), 1);
}

#[test]
fn inv_store_02_3_skip_policy_does_not_touch_existing_row() {
    let db = db();
    let repo = PatientRepo::new(&db);
    let first = repo.upsert(&patient("张三", "13800138000"), MergePolicy::Skip).unwrap();
    assert!(matches!(first, UpsertOutcome::Created(_)));

    let mut changed = patient("张三", "13800138000");
    changed.note = Some("这次不该被写进去".into());
    let second = repo.upsert(&changed, MergePolicy::Skip).unwrap();
    assert!(matches!(second, UpsertOutcome::Existing(_)));
    assert_eq!(second.uuid(), first.uuid());

    let stored = repo.get(first.uuid()).unwrap().unwrap();
    assert_eq!(stored.note, None, "Skip 语义下库中该行必须逐字段不变");
}

#[test]
fn neg_store_02_3_overwrite_policy_does_write() {
    let db = db();
    let repo = PatientRepo::new(&db);
    let first = repo.upsert(&patient("张三", "13800138000"), MergePolicy::Skip).unwrap();
    let mut changed = patient("张三", "13800138000");
    changed.note = Some("覆盖".into());
    let second = repo.upsert(&changed, MergePolicy::Overwrite).unwrap();
    assert!(matches!(second, UpsertOutcome::Updated(_)));
    assert_eq!(repo.get(first.uuid()).unwrap().unwrap().note.as_deref(), Some("覆盖"));
}

#[test]
fn inv_store_02_2_void_cascades_pending_tasks() {
    let db = db();
    let (_, visit_uuid, _, _) = seed(&db);
    let visits = VisitRepo::new(&db);
    assert_eq!(visits.pending_tasks(visit_uuid).unwrap(), 1);
    let cancelled = visits.void(visit_uuid, "录错").unwrap();
    assert_eq!(cancelled, 1);
    assert_eq!(visits.pending_tasks(visit_uuid).unwrap(), 0, "作废后不得有 pending 任务");
}

#[test]
fn neg_store_02_2_bypassing_void_leaves_orphan_pending_task() {
    let db = db();
    let (_, visit_uuid, _, _) = seed(&db);
    // 绕过 void，直接软删 visit
    db.execute(
        "UPDATE visit SET deleted_at = '1' WHERE uuid = ?",
        &[Value::Text(visit_uuid.to_string())],
    )
    .unwrap();
    let n = db
        .count(
            "SELECT COUNT(*) FROM task WHERE visit_uuid = ? AND status='pending' AND deleted_at IS NULL",
            &[Value::Text(visit_uuid.to_string())],
        )
        .unwrap();
    assert_eq!(n, 1, "绕过 void 会留下孤儿任务 —— 级联不是自动的，只能靠唯一入口");
}

#[test]
fn inv_store_02_5_seq_no_makes_second_same_day_visit_representable() {
    let db = db();
    let (patient_uuid, _, _, _) = seed(&db);
    let visits = VisitRepo::new(&db);
    let date = Date::from_ymd(2026, 1, 5).unwrap();
    assert_eq!(visits.max_seq_no(patient_uuid, date, "门诊").unwrap(), 1);
    let v = NewVisit { outpatient_no: None, report_date: None, report_conclusion: None,
        patient_uuid,
        visit_date: date,
        visit_type: "门诊".into(),
        chief_complaint: None,
        diagnosis: None,
        endoscopy: None,
        pathology: None,
        hp_status: None,
        treatment: None,
        memo: None,
    };
    let second = visits.insert(&v, 2).unwrap();
    assert!(visits.get(second).unwrap().is_some());
    assert_eq!(visits.max_seq_no(patient_uuid, date, "门诊").unwrap(), 2);
}

#[test]
fn neg_store_02_5_same_seq_no_collides() {
    let db = db();
    let (patient_uuid, _, _, _) = seed(&db);
    let v = NewVisit { outpatient_no: None, report_date: None, report_conclusion: None,
        patient_uuid,
        visit_date: Date::from_ymd(2026, 1, 5).unwrap(),
        visit_type: "门诊".into(),
        chief_complaint: None,
        diagnosis: None,
        endoscopy: None,
        pathology: None,
        hp_status: None,
        treatment: None,
        memo: None,
    };
    assert!(VisitRepo::new(&db).insert(&v, 1).is_err(), "seq_no 重复必须撞唯一索引");
}

// ---- SLICE-STORE-03：template / task ----

#[test]
fn inv_store_03_2_today_and_overdue_are_disjoint() {
    let db = db();
    let (_, visit_uuid, tpl, _) = seed(&db);
    let today = Date::from_ymd(2026, 4, 5).unwrap();
    let tasks = TaskRepo::new(&db);
    let due_today = tasks.due_on(today).unwrap();
    let overdue = tasks.overdue(today).unwrap();
    assert_eq!(due_today.len(), 1);
    assert_eq!(overdue.len(), 0);

    // 把任务挪到昨天：必须从今日消失、出现在逾期
    let t = &due_today[0];
    db.execute(
        "UPDATE task SET due_date = ?, base_date = ? WHERE uuid = ?",
        &[
            Value::Text(today.add_days(-1).to_string()),
            Value::Text(today.add_days(-91).to_string()),
            Value::Text(t.uuid.to_string()),
        ],
    )
    .unwrap();
    let due_today = tasks.due_on(today).unwrap();
    let overdue = tasks.overdue(today).unwrap();
    assert!(due_today.is_empty());
    assert_eq!(overdue.len(), 1);
    let _ = (visit_uuid, tpl);
}

#[test]
fn neg_store_03_2_using_le_for_overdue_breaks_disjointness() {
    let db = db();
    let today = Date::from_ymd(2026, 4, 5).unwrap();
    let _ = seed(&db);
    // 模拟退化：overdue 用 <=
    let n = db
        .count(
            "SELECT COUNT(*) FROM task WHERE status='pending' AND due_date <= ? AND deleted_at IS NULL",
            &[Value::Text(today.to_string())],
        )
        .unwrap();
    let m = db
        .count(
            "SELECT COUNT(*) FROM task WHERE status='pending' AND due_date = ? AND deleted_at IS NULL",
            &[Value::Text(today.to_string())],
        )
        .unwrap();
    assert!(n >= 1 && m == 1, "<= 会让今日任务同时出现在两个集合里");
}

#[test]
fn inv_store_03_1_duplicate_node_seq_is_rejected_atomically() {
    let db = db();
    let (_, visit_uuid, tpl, _) = seed(&db);
    let dup = NewTask {
        visit_uuid,
        template_uuid: tpl,
        template_name: "胃病随访".into(),
        node_seq: 1, // 已存在
        offset_days: 90,
        base_date: Date::from_ymd(2026, 1, 5).unwrap(),
        base_mode: BaseMode::Actual,
        due_date: Date::from_ymd(2026, 4, 5).unwrap(),
        task_kind: TaskKind::Symptom,
        origin: None,
    };
    let before = db.count("SELECT COUNT(*) FROM task", &[]).unwrap();
    assert!(TaskRepo::new(&db).insert_many(&[dup]).is_err());
    assert_eq!(db.count("SELECT COUNT(*) FROM task", &[]).unwrap(), before, "整批必须回滚");
}

// ---- SLICE-STORE-04：record 与事务 ----

fn register_req(task_uuid: Uuid, status: ConnectStatus) -> RegisterRequest {
    RegisterRequest {
        task_uuid,
        contact_date: Date::from_ymd(2026, 4, 5).unwrap(),
        channel: Channel::Phone,
        connect_status: status,
        symptom: if status.is_connected() { Some("好转".into()) } else { None },
        adherence: None,
        need_revisit: None,
        feedback: if status.is_connected() { Some("继续观察".into()) } else { None },
        hp_tested: None,
        hp_result: None,
        biopsy_done: None,
        biopsy_result: None,
    }
}

#[test]
fn inv_store_04_1_success_writes_record_and_closes_task() {
    let db = db();
    let (_, _, _, task_uuid) = seed(&db);
    let out = register_followup(&db, &register_req(task_uuid, ConnectStatus::Connected), None).unwrap();
    assert!(out.next_task_uuid.is_none(), "next_task=None 表示结束随访");
    assert_eq!(db.count("SELECT COUNT(*) FROM record", &[]).unwrap(), 1);
    let status = db
        .query_one("SELECT status FROM task WHERE uuid = ?", &[Value::Text(task_uuid.to_string())])
        .unwrap()
        .unwrap();
    assert_eq!(status[0].as_text(), Some("done"));
}

#[test]
fn inv_store_04_1_failure_rolls_back_all_tables() {
    let db = db();
    let (_, _, _, task_uuid) = seed(&db);
    let before = business_counts(&db).unwrap();
    for fault in [1u8, 2, 3] {
        let err = register_followup_with_fault(
            &db,
            &register_req(task_uuid, ConnectStatus::Connected),
            None,
            Some(fault),
        );
        assert!(err.is_err(), "注入故障 @{fault} 必须失败");
        assert_eq!(
            business_counts(&db).unwrap(),
            before,
            "故障 @{fault} 回滚后六张业务表计数必须与失败前完全一致"
        );
    }
}

#[test]
fn neg_store_04_2_without_transaction_half_written_row_survives() {
    // 模拟「三步拆成独立写入」：只做前两步，第三步不做 —— 留下半成品。
    let db = db();
    let (_, _, _, task_uuid) = seed(&db);
    db.execute(
        "INSERT INTO record(uuid,task_uuid,contact_date,channel,connect_status,updated_at) \
         VALUES (?,?,?,?,?,?)",
        &[
            Value::Text(Uuid::new_v4().to_string()),
            Value::Text(task_uuid.to_string()),
            Value::Text("2026-04-05".into()),
            Value::Text("phone".into()),
            Value::Text("connected".into()),
            Value::Text("0".into()),
        ],
    )
    .unwrap();
    let status = db
        .query_one("SELECT status FROM task WHERE uuid = ?", &[Value::Text(task_uuid.to_string())])
        .unwrap()
        .unwrap();
    assert_eq!(
        status[0].as_text(),
        Some("pending"),
        "没有事务就会出现「有 record、task 仍 pending」的半成品 —— 这正是要防的"
    );
}

#[test]
fn inv_store_04_2_non_connected_with_clinical_fields_is_rejected() {
    let db = db();
    let (_, _, _, task_uuid) = seed(&db);
    let mut req = register_req(task_uuid, ConnectStatus::Unreachable);
    req.symptom = Some("不该有".into());
    match register_followup(&db, &req, None) {
        Err(RecordError::ClinicalFieldsNotApplicable) => {}
        other => panic!("未接通带临床字段必须被拒，实际 {other:?}"),
    }
    assert_eq!(db.count("SELECT COUNT(*) FROM record", &[]).unwrap(), 0);
}

#[test]
fn inv_store_04_3_reschedule_keeps_equation_and_records_history() {
    let db = db();
    let (_, _, _, task_uuid) = seed(&db);
    let tasks = TaskRepo::new(&db);
    let new_due = Date::from_ymd(2026, 5, 1).unwrap();
    tasks.reschedule(task_uuid, new_due, Some("患者要求")).unwrap();

    let t = tasks.get(task_uuid).unwrap().unwrap();
    assert_eq!(t.due_date, new_due);
    assert_eq!(
        t.base_date.add_days(t.offset_days as i64),
        new_due,
        "改期后 due_date 必须仍等于 base_date + offset_days"
    );
    assert_eq!(tasks.reschedule_count(task_uuid).unwrap(), 1);

    tasks.reschedule(task_uuid, Date::from_ymd(2026, 5, 8).unwrap(), None).unwrap();
    assert_eq!(tasks.reschedule_count(task_uuid).unwrap(), 2, "每次改期都要留痕");
}

// ---- SLICE-STORE-05：数据保全 ----

#[test]
fn inv_store_05_2_tampered_backup_is_rejected() {
    let dir = std::env::temp_dir().join(format!("folu_bk_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("db.sqlite3");
    let db = Db::open(db_path.to_str().unwrap()).unwrap();
    migrate(&db).unwrap();
    let _ = seed(&db);

    let bk = dir.join("b.fbk");
    create_backup(&db, &db_path, &bk, "口令").unwrap();

    // 还原会替换库文件：先关掉连接（与桌面外壳的 restore 命令同一约定 ——
    // Windows 上 rename 覆盖一个仍被打开的文件会失败，macOS 不会）。
    drop(db);

    // 未篡改可还原
    assert!(restore_backup(&db_path, &bk, "口令").is_ok());

    // 改动任意 1 字节
    let mut bytes = std::fs::read(&bk).unwrap();
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0x01;
    std::fs::write(&bk, &bytes).unwrap();
    match restore_backup(&db_path, &bk, "口令") {
        Err(BackupError::Tampered) => {}
        other => panic!("篡改必须被拒，实际 {other:?}"),
    }

    // 错误口令同样被拒（认证加密的固有性质）
    let db = Db::open(db_path.to_str().unwrap()).unwrap();
    let bk2 = dir.join("b2.fbk");
    create_backup(&db, &db_path, &bk2, "口令").unwrap();
    drop(db);
    assert!(matches!(
        restore_backup(&db_path, &bk2, "错口令"),
        Err(BackupError::Tampered)
    ));

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn inv_store_05_5_restore_removes_stale_sidecars() {
    // 还原前库旁残留的 -wal / -shm / -journal 会被 SQLite 回放到刚还原的库上。
    let dir = std::env::temp_dir().join(format!("folu_sc_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("db.sqlite3");
    let db = Db::open(db_path.to_str().unwrap()).unwrap();
    migrate(&db).unwrap();
    let _ = seed(&db);
    let bk = dir.join("b.fbk");
    create_backup(&db, &db_path, &bk, "口令").unwrap();
    drop(db);

    // 人为放三个 sidecar
    let mut sidecars = Vec::new();
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut s = db_path.as_os_str().to_os_string();
        s.push(suffix);
        let p = std::path::PathBuf::from(s);
        std::fs::write(&p, b"stale").unwrap();
        sidecars.push(p);
    }

    restore_backup(&db_path, &bk, "口令").unwrap();
    for p in &sidecars {
        assert!(!p.exists(), "还原后 sidecar 必须已删除：{}", p.display());
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn neg_store_05_1_plaintext_backup_would_leak_patient_name() {
    // 证明「不加密」会泄露：直接把库文件当备份，明文姓名可被搜到。
    let dir = std::env::temp_dir().join(format!("folu_pl_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("db.sqlite3");
    let db = Db::open(db_path.to_str().unwrap()).unwrap();
    migrate(&db).unwrap();
    let _ = seed(&db);
    drop(db);

    let plain = std::fs::read(&db_path).unwrap();
    assert!(
        plain.windows(6).any(|w| w == "张三".as_bytes()),
        "未加密的库文件里能直接搜到患者姓名 —— 备份必须加密"
    );

    // 加密后的备份里搜不到
    let db = Db::open(db_path.to_str().unwrap()).unwrap();
    let bk = dir.join("enc.fbk");
    create_backup(&db, &db_path, &bk, "口令").unwrap();
    let enc = std::fs::read(&bk).unwrap();
    assert!(
        !enc.windows(6).any(|w| w == "张三".as_bytes()),
        "加密备份里不得出现明文姓名"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn inv_store_05_3_clear_requires_confirmation() {
    let db = db();
    let _ = seed(&db);
    assert!(matches!(
        clear_all_data(&db, false),
        Err(BackupError::ConfirmationRequired)
    ));
    assert_ne!(db.count("SELECT COUNT(*) FROM patient", &[]).unwrap(), 0, "未确认不得清空");

    clear_all_data(&db, true).unwrap();
    for (t, n) in all_counts(&db).unwrap() {
        assert_eq!(n, 0, "确认后 {t} 必须清空");
    }
}

#[test]
fn inv_store_05_4_data_dir_is_not_temporary() {
    let dir = folu_core::store::backup::data_dir().unwrap();
    let s = dir.to_string_lossy().to_lowercase();
    assert!(!s.contains("/tmp"), "库文件不得落在临时目录：{s}");
    assert!(!s.contains("/temp"), "库文件不得落在临时目录：{s}");
}

#[test]
fn inv_store_05_4_data_dir_is_platform_user_data_with_folu_suffix() {
    // NFR-006：按平台解析用户数据目录，同一份代码不靠用户配置。
    let dir = folu_core::store::backup::data_dir().unwrap();
    let s = dir.to_string_lossy().to_string();
    assert!(s.ends_with("Folu"), "数据目录必须以 Folu 结尾：{s}");

    #[cfg(target_os = "macos")]
    assert!(
        s.contains("Library/Application Support"),
        "macOS 数据目录应在 Application Support 下：{s}"
    );
    #[cfg(target_os = "windows")]
    {
        let low = s.to_lowercase();
        assert!(
            low.contains("appdata") || low.contains("local"),
            "Windows 数据目录应来自 LOCALAPPDATA：{s}"
        );
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    assert!(
        s.contains(".local/share") || std::env::var("XDG_DATA_HOME").is_ok(),
        "Linux 数据目录应来自 XDG_DATA_HOME 或 ~/.local/share：{s}"
    );
}

#[test]
fn inv_store_05_6_bundled_sqlite_is_new_enough_for_the_schema() {
    // 迁移用到 ALTER TABLE RENAME COLUMN（3.25+）与部分索引（3.8+）；
    // bundled 静态库保证 Windows 上不依赖系统 libsqlite3。
    let v = folu_core::store::sqlite::Db::version();
    let mut it = v.split('.');
    let major: u32 = it.next().unwrap_or("0").parse().unwrap_or(0);
    let minor: u32 = it.next().unwrap_or("0").parse().unwrap_or(0);
    assert!(
        major > 3 || (major == 3 && minor >= 35),
        "SQLite 版本过低（{v}）：RENAME COLUMN 等特性不可用"
    );
}

#[test]
fn inv_store_05_5_business_table_count_is_six() {
    assert_eq!(BUSINESS_TABLES.len(), 6);
    assert_eq!(TABLES.len(), 8);
    let _ = TaskStatus::Pending;
}

// ---- v2：从真实 v1 库升级的路径 ----

#[test]
fn inv_store_v2_migration_brings_a_v1_database_up_to_v2() {
    use folu_core::store::schema::{MIGRATIONS, SCHEMA_VERSION};
    // 先只跑 v1（模拟已发布的旧库）
    let db = Db::open_memory().unwrap();
    db.exec_batch(MIGRATIONS[0].1).unwrap();
    db.exec_batch("PRAGMA user_version = 1;").unwrap();
    // 旧库里 record 列名是 conclusion（v1 的原始 DDL）
    let cols_v1 = columns_of(&db, "record").unwrap();
    assert!(cols_v1.contains(&"conclusion".to_string()), "v1 的 record 列：{cols_v1:?}");

    // 升级
    migrate(&db).unwrap();
    assert_eq!(db.count("PRAGMA user_version", &[]).unwrap() as i32, SCHEMA_VERSION);
    let cols_v2 = columns_of(&db, "record").unwrap();
    assert!(cols_v2.contains(&"feedback".to_string()), "v2 后 record 应有 feedback：{cols_v2:?}");
    assert!(!cols_v2.contains(&"conclusion".to_string()));

    // visit / patient 的新列也在
    assert!(columns_of(&db, "visit").unwrap().contains(&"outpatient_no".to_string()));
    assert!(columns_of(&db, "visit").unwrap().contains(&"report_date".to_string()));
    assert!(columns_of(&db, "visit").unwrap().contains(&"report_conclusion".to_string()));
    assert!(columns_of(&db, "patient").unwrap().contains(&"patient_no".to_string()));
}

#[test]
fn neg_store_v2_if_v1_ddl_used_feedback_the_upgrade_would_fail() {
    // 反证：v1 的 DDL 一旦被改成 feedback，v2 的 RENAME conclusion TO feedback 就会失败
    // —— 老库升不上来。这条断言锁住「已发布的迁移不得回改」。
    use folu_core::store::schema::MIGRATIONS;
    let v1 = MIGRATIONS[0].1;
    assert!(v1.contains("conclusion     TEXT") || v1.contains("conclusion TEXT"),
        "v1 迁移的 record 列必须是 conclusion");
    assert!(!v1.contains("feedback"), "v1 迁移不得出现 feedback");
}
