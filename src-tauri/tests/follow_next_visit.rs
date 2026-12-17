//! 集成用例：`SLICE-FOLLOW-07` 回访时间填写组件与平台录入（后端侧）。
//!
//! 覆盖 §9.7 的 `INV-SLICE-FOLLOW-07-1..4` 与对应 `NEG-`：
//! 录入回访时间 = 改期该患者最早一条待办任务（重设 `base_date` + 追加 `task_reschedule`），
//! 不新建任务、不写 record；日期下限与无待办任务的拒绝路径；检索行 `next_due_date`。

use folu_core::commands::{search_page, set_next_visit, SetNextVisitInput};
use folu_core::date::Date;
use folu_core::domain::query::Filter;
use folu_core::domain::schedule::{verify, TaskFacts};
use folu_core::store::migrate::migrate;
use folu_core::store::patient::{Gender, MergePolicy, NewPatient, PatientRepo};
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

/// 建一个患者 + 一次就诊 + 模板 + `n_tasks` 个任务（间隔 30 / 90 / 180 天）。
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
        let offset = match seq {
            1 => 30,
            2 => 90,
            _ => 180,
        };
        TemplateRepo::new(db)
            .add_node(tpl, seq, offset, TaskKind::Symptom)
            .unwrap();
        tasks.push(NewTask {
            visit_uuid,
            template_uuid: tpl,
            template_name: "胃病随访".into(),
            node_seq: seq,
            offset_days: offset,
            base_date: base,
            base_mode: BaseMode::Actual,
            due_date: base.add_days(offset as i64),
            task_kind: TaskKind::Symptom,
            origin: None,
        });
    }
    let uuids = TaskRepo::new(db).insert_many(&tasks).unwrap();
    (patient_uuid, visit_uuid, tpl, uuids)
}

fn facts_of(db: &Db, task: Uuid) -> TaskFacts {
    let t = TaskRepo::new(db).get(task).unwrap().unwrap();
    TaskFacts {
        base_date: t.base_date,
        offset_days: t.offset_days,
        due_date: t.due_date,
        base_mode: t.base_mode,
        origin: None,
    }
}

fn input(patient: Uuid, date: &str) -> SetNextVisitInput {
    SetNextVisitInput {
        patient_uuid: patient.to_string(),
        next_visit: date.to_string(),
    }
}

// ---- INV-SLICE-FOLLOW-07-1：改期最早待办任务，等式仍成立，留痕 +1，任务数不变 ----

#[test]
fn set_next_visit_reschedules_earliest_task() {
    let db = db();
    let base = d(2026, 1, 5);
    let (patient, _visit, _tpl, tasks) = seed_with_tasks(&db, 3, base);
    let today = d(2026, 3, 1);
    let target = d(2026, 3, 20);

    let out = set_next_visit(&db, &input(patient, "2026-03-20"), today).unwrap();
    assert_eq!(out.task_uuid, tasks[0].to_string(), "改的是最早一条待办任务");
    assert_eq!(out.original_due, "2026-02-04");
    assert_eq!(out.due_date, "2026-03-20");

    let repo = TaskRepo::new(&db);
    let first = repo.get(tasks[0]).unwrap().unwrap();
    assert_eq!(first.due_date, target);
    assert_eq!(first.base_date.add_days(first.offset_days as i64), target, "等式仍成立");
    assert!(verify(&facts_of(&db, tasks[0])).is_ok());
    assert_eq!(repo.reschedule_count(tasks[0]).unwrap(), 1, "追加一条改期留痕");
    assert_eq!(db.count("SELECT COUNT(*) FROM task", &[]).unwrap(), 3, "任务数不变");
    assert_eq!(db.count("SELECT COUNT(*) FROM record", &[]).unwrap(), 0, "不写 record");
    // 其余任务原样
    assert_eq!(repo.get(tasks[1]).unwrap().unwrap().due_date, d(2026, 4, 5));
    assert_eq!(repo.get(tasks[2]).unwrap().unwrap().due_date, d(2026, 7, 4));
}

#[test]
fn neg_only_due_date_change_breaks_equation() {
    // 反证：只 UPDATE due_date 不重设 base_date，verify 必须报红。
    let db = db();
    let (patient, _visit, _tpl, tasks) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    set_next_visit(&db, &input(patient, "2026-03-20"), d(2026, 3, 1)).unwrap();
    assert!(verify(&facts_of(&db, tasks[0])).is_ok());

    // 模拟错误实现：直接改 due_date，不动 base_date
    db.execute(
        "UPDATE task SET due_date = ? WHERE uuid = ?",
        &[Value::Text("2026-04-20".into()), Value::Text(tasks[0].to_string())],
    )
    .unwrap();
    let broken = verify(&facts_of(&db, tasks[0]));
    assert!(broken.is_err(), "只改 due_date 必须让等式校验报红");
    assert_eq!(broken.unwrap_err().expected, d(2026, 3, 20));
}

// ---- INV-SLICE-FOLLOW-07-2：最早 = due_date 最小，同日按 node_seq 最小 ----

#[test]
fn earliest_is_lowest_due_date_then_node_seq() {
    let db = db();
    let base = d(2026, 1, 5);
    let (patient, _visit, _tpl, tasks) = seed_with_tasks(&db, 3, base);

    // 把节点 3 的到期日改到最早（2026-01-20）—— 按 due_date 它才是「最早一条」
    db.execute(
        "UPDATE task SET due_date = ? WHERE uuid = ?",
        &[Value::Text("2026-01-20".into()), Value::Text(tasks[2].to_string())],
    )
    .unwrap();
    let out = set_next_visit(&db, &input(patient, "2026-03-20"), d(2026, 3, 1)).unwrap();
    assert_eq!(out.task_uuid, tasks[2].to_string(), "按 due_date 取最早，不是按 node_seq");

    // 同日两条：node_seq 小的那条先
    let p3 = PatientRepo::new(&db)
        .upsert(
            &NewPatient {
                patient_no: None,
                name: "李四".into(),
                gender: Gender::Female,
                birth_date: Some(d(1981, 2, 2)),
                phone: Some(phone(2)),
                medical_no: None,
                note: None,
            },
            MergePolicy::Skip,
        )
        .unwrap()
        .uuid();
    let v3 = VisitRepo::new(&db)
        .insert(
            &NewVisit {
                outpatient_no: None,
                report_date: None,
                report_conclusion: None,
                patient_uuid: p3,
                visit_date: base,
                visit_type: "门诊".into(),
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
    let tpl3 = TemplateRepo::new(&db).create("同名模板", None).unwrap();
    let mk = |seq: i32| NewTask {
        visit_uuid: v3,
        template_uuid: tpl3,
        template_name: "同名模板".into(),
        node_seq: seq,
        offset_days: 30,
        base_date: d(2026, 3, 1),
        base_mode: BaseMode::Actual,
        due_date: d(2026, 3, 31),
        task_kind: TaskKind::Symptom,
        origin: None,
    };
    // 先插 node_seq 2，再插 node_seq 1，两者 due_date 相同
    let a = TaskRepo::new(&db).insert_many(&[mk(2)]).unwrap()[0];
    let b = TaskRepo::new(&db).insert_many(&[mk(1)]).unwrap()[0];
    let out2 = set_next_visit(&db, &input(p3, "2026-04-10"), d(2026, 3, 1)).unwrap();
    assert_eq!(out2.task_uuid, b.to_string(), "同日取 node_seq 最小（1 而不是 2）");
    assert_eq!(TaskRepo::new(&db).get(a).unwrap().unwrap().due_date, d(2026, 3, 31));
}

#[test]
fn neg_max_due_date_picked_would_fail() {
    // 反证：若取 MAX(due_date)（第 3 节点），改的就不是最早那条。
    let db = db();
    let (patient, _visit, _tpl, tasks) = seed_with_tasks(&db, 3, d(2026, 1, 5));
    let out = set_next_visit(&db, &input(patient, "2026-03-20"), d(2026, 3, 1)).unwrap();
    assert_ne!(out.task_uuid, tasks[2].to_string(), "不是取最晚的第 3 节点");
    assert_eq!(TaskRepo::new(&db).get(tasks[2]).unwrap().unwrap().due_date, d(2026, 7, 4));
}

// ---- INV-SLICE-FOLLOW-07-3：日期下限与无待办任务的拒绝路径，库不变 ----

#[test]
fn rejects_date_before_today_and_leaves_db_unchanged() {
    let db = db();
    let (patient, _visit, _tpl, tasks) = seed_with_tasks(&db, 3, d(2026, 1, 5));
    let err = set_next_visit(&db, &input(patient, "2026-02-28"), d(2026, 3, 1)).unwrap_err();
    assert_eq!(err.code, "invalid_next_visit");
    assert_eq!(db.count("SELECT COUNT(*) FROM task_reschedule", &[]).unwrap(), 0);
    assert_eq!(
        TaskRepo::new(&db).get(tasks[0]).unwrap().unwrap().due_date,
        d(2026, 2, 4),
        "被拒后原到期日不变"
    );

    // 边界：等于今天允许
    let ok = set_next_visit(&db, &input(patient, "2026-03-01"), d(2026, 3, 1)).unwrap();
    assert_eq!(ok.due_date, "2026-03-01");
}

#[test]
fn neg_without_lower_bound_yesterday_would_be_written() {
    // 反证：去掉下限检查后，昨天的日期会写进去并让任务立刻逾期。
    let db = db();
    let (patient, _visit, _tpl, tasks) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    let today = d(2026, 3, 1);
    let yesterday = d(2026, 2, 28);
    TaskRepo::new(&db)
        .reschedule(tasks[0], yesterday, Some("模拟无下限检查"))
        .unwrap();
    let t = TaskRepo::new(&db).get(tasks[0]).unwrap().unwrap();
    assert!(t.due_date < today, "无下限检查时任务立刻变成逾期");
    // 而经用例入口的同一日期被拒
    let err = set_next_visit(&db, &input(patient, "2026-02-28"), today).unwrap_err();
    assert_eq!(err.code, "invalid_next_visit");
}

#[test]
fn rejects_patient_without_pending_task() {
    let db = db();
    let (patient, _visit, _tpl, tasks) = seed_with_tasks(&db, 2, d(2026, 1, 5));
    for t in &tasks {
        TaskRepo::new(&db).set_status(*t, folu_core::store::task::TaskStatus::Done).unwrap();
    }
    let err = set_next_visit(&db, &input(patient, "2026-03-20"), d(2026, 3, 1)).unwrap_err();
    assert_eq!(err.code, "no_pending_task");
    assert_eq!(db.count("SELECT COUNT(*) FROM task_reschedule", &[]).unwrap(), 0);
}

#[test]
fn skips_done_task_and_picks_next_pending() {
    let db = db();
    let (patient, _visit, _tpl, tasks) = seed_with_tasks(&db, 2, d(2026, 1, 5));
    TaskRepo::new(&db)
        .set_status(tasks[0], folu_core::store::task::TaskStatus::Done)
        .unwrap();
    let out = set_next_visit(&db, &input(patient, "2026-03-20"), d(2026, 3, 1)).unwrap();
    assert_eq!(out.task_uuid, tasks[1].to_string(), "已完成的任务不算待办");
}

// ---- INV-SLICE-FOLLOW-07-4：检索行 next_due_date = 最早待办任务的 due_date ----

#[test]
fn search_next_due_date_is_earliest_pending() {
    let db = db();
    let base = d(2026, 1, 5);
    let (patient, _visit, _tpl, _tasks) = seed_with_tasks(&db, 3, base);
    let page = search_page(&db, &Filter { name_like: Some("张".into()), ..Default::default() }, 0, 20)
        .unwrap();
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.rows[0].next_due_date.as_deref(), Some("2026-02-04"), "最早一条待办任务的到期日");

    set_next_visit(&db, &input(patient, "2026-03-20"), d(2026, 3, 1)).unwrap();
    let page = search_page(&db, &Filter { name_like: Some("张".into()), ..Default::default() }, 0, 20)
        .unwrap();
    assert_eq!(page.rows[0].next_due_date.as_deref(), Some("2026-03-20"), "改期后随之变化");
}

#[test]
fn neg_max_subquery_would_report_last_node() {
    // 反证：子查询若取 MAX(due_date)，next_due_date 会等于第 3 节点日期（2026-07-04）。
    let db = db();
    let (_patient, _visit, _tpl, _tasks) = seed_with_tasks(&db, 3, d(2026, 1, 5));
    let page = search_page(&db, &Filter { name_like: Some("张".into()), ..Default::default() }, 0, 20)
        .unwrap();
    assert_ne!(page.rows[0].next_due_date.as_deref(), Some("2026-07-04"));
    let max: String = db
        .query_one("SELECT MAX(due_date) FROM task WHERE status = 'pending'", &[])
        .unwrap()
        .unwrap()[0]
        .as_text()
        .unwrap()
        .to_string();
    assert_ne!(page.rows[0].next_due_date.as_deref(), Some(max.as_str()));
}

#[test]
fn search_next_due_date_is_null_without_pending_task() {
    let db = db();
    let (patient, _visit, _tpl, tasks) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    let _ = patient;
    for t in &tasks {
        TaskRepo::new(&db)
            .set_status(*t, folu_core::store::task::TaskStatus::Done)
            .unwrap();
    }
    let page = search_page(&db, &Filter::default(), 0, 20).unwrap();
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.rows[0].next_due_date, None);
}
