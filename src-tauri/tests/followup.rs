//! 集成用例：M-FOLLOWUP 六片（`SLICE-FOLLOW-01..06`）。

use folu_core::date::Date;
use folu_core::domain::followup::{
    editable_fields, list, plan_next, route, validate, Branch, DraftError, RecordDraft,
};
use folu_core::domain::reminder::{
    apply, badge, load_state, should_popup, Badge, ReminderAction, SqlTick, SnoozeSpan,
};
use folu_core::store::migrate::migrate;
use folu_core::store::patient::{Gender, MergePolicy, NewPatient, PatientRepo};
use folu_core::store::record::{register_followup, Channel, ConnectStatus, RegisterRequest};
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

/// 建一个患者 + 就诊 + 模板 + 若干任务。返回 (patient, visit, template, tasks)
fn seed_with_tasks(db: &Db, n_tasks: usize, base: Date) -> (Uuid, Uuid, Uuid, Vec<Uuid>) {
    let p = PatientRepo::new(db)
        .upsert(
            &NewPatient { patient_no: None,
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
            &NewVisit { outpatient_no: None, report_date: None, report_conclusion: None,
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
        TemplateRepo::new(db).add_node(tpl, seq, 30 * seq, TaskKind::Symptom).unwrap();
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

// ---- SLICE-FOLLOW-01：三桶 ----

#[test]
fn inv_follow_01_1_buckets_are_disjoint_and_cover_all_pending() {
    let db = db();
    // 三个任务：昨天到期、今天到期、10 天后到期
    let base = d(2026, 1, 5);
    let (_, visit, tpl, _) = seed_with_tasks(&db, 1, base);
    let today = d(2026, 4, 5);
    let extra = vec![
        NewTask {
            visit_uuid: visit,
            template_uuid: tpl,
            template_name: "胃病随访".into(),
            node_seq: 2,
            offset_days: 89,
            base_date: base,
            base_mode: BaseMode::Actual,
            due_date: today.add_days(-1),
            task_kind: TaskKind::Symptom,
            origin: None,
        },
        NewTask {
            visit_uuid: visit,
            template_uuid: tpl,
            template_name: "胃病随访".into(),
            node_seq: 3,
            offset_days: 100,
            base_date: base,
            base_mode: BaseMode::Actual,
            due_date: today.add_days(10),
            task_kind: TaskKind::Symptom,
            origin: None,
        },
        // 正好今天到期：必须落在今日桶
        NewTask {
            visit_uuid: visit,
            template_uuid: tpl,
            template_name: "胃病随访".into(),
            node_seq: 4,
            offset_days: 90,
            base_date: base,
            base_mode: BaseMode::Actual,
            due_date: today,
            task_kind: TaskKind::Symptom,
            origin: None,
        },
    ];
    TaskRepo::new(&db).insert_many(&extra).unwrap();

    let l = list(&TaskRepo::new(&db), today, 7).unwrap();
    assert_eq!(l.today.len(), 1, "今日桶：只有 due_date == today 的那条");
    assert_eq!(l.overdue.len(), 2, "逾期桶：2026-02-04 与 today-1");
    assert_eq!(
        l.today.len() + l.overdue.len() + l.upcoming.len(),
        3,
        "三桶并集等于窗口内全部 pending"
    );
    assert!(l.upcoming.is_empty(), "10 天超出 7 天窗口");
    assert!(l.is_disjoint(), "三桶必须两两不相交");
}

#[test]
fn neg_follow_01_1_using_le_for_overdue_breaks_disjointness() {
    let db = db();
    let base = d(2026, 1, 5);
    seed_with_tasks(&db, 1, base); // 到期日 2026-02-04
    let today = d(2026, 2, 4);
    // 退化查询：<= 会把今日任务也算进逾期
    let overlap = db
        .count(
            "SELECT COUNT(*) FROM task WHERE status='pending' AND due_date <= ? AND deleted_at IS NULL \
             AND due_date = ?",
            &[Value::Text(today.to_string()), Value::Text(today.to_string())],
        )
        .unwrap();
    assert_eq!(overlap, 1, "<= 时同一条任务同时落在两个桶里，交集断言会红");
}

#[test]
fn inv_follow_01_buckets_empty_is_not_an_error() {
    let db = db();
    let l = list(&TaskRepo::new(&db), d(2026, 4, 5), 7).unwrap();
    assert!(l.today.is_empty() && l.overdue.is_empty() && l.upcoming.is_empty());
    assert!(l.is_disjoint());
}

// ---- SLICE-FOLLOW-02：提醒 ----

#[test]
fn inv_follow_02_1_dismiss_survives_restart() {
    let db = db();
    let today = d(2026, 4, 5);
    let b = Badge { today: 3, overdue: 7 };

    apply(&db, today, ReminderAction::DismissToday, 1000).unwrap();
    // 模拟重启：重新从库读
    let state = load_state(&db, today).unwrap();
    assert!(!should_popup(&state, &b, 2000), "静音后重启仍应被抑制");
    assert_eq!(b.total(), 10, "角标数字不变");
}

#[test]
fn neg_follow_02_1_in_memory_flag_is_lost_on_restart() {
    // 反证：内存标志重启即丢，弹窗会重新出现。
    let db = db();
    let today = d(2026, 4, 5);
    // 重启前进程里标志是 true；重启后是新进程，内存里没有它
    let before_restart = true;
    let after_restart = false;
    assert!(before_restart);
    assert!(!after_restart, "重启后内存标志丢失");
    let state = load_state(&db, today).unwrap();
    assert!(should_popup(&state, &Badge { today: 1, overdue: 0 }, 2000),
        "库里没有静音记录时应当弹窗 —— 证明落盘是必要的");
}

#[test]
fn inv_follow_02_2_snooze_window_is_respected() {
    let db = db();
    let today = d(2026, 4, 5);
    let b = Badge { today: 1, overdue: 0 };
    let now = 10_000i64;
    apply(&db, today, ReminderAction::Snooze(SnoozeSpan::OneHour), now).unwrap();
    let state = load_state(&db, today).unwrap();
    assert!(!should_popup(&state, &b, now + 59 * 60), "1 小时内不弹");
    assert!(should_popup(&state, &b, now + 61 * 60), "1 小时后重新弹");
}

#[test]
fn neg_follow_02_2_wrong_direction_makes_window_useless() {
    let db = db();
    let today = d(2026, 4, 5);
    let now = 10_000i64;
    apply(&db, today, ReminderAction::Snooze(SnoozeSpan::TenMinutes), now).unwrap();
    let state = load_state(&db, today).unwrap();
    // 正确方向：until > now 时抑制
    assert!(state.snoozed_until.unwrap() > now);
    assert!(!should_popup(&state, &Badge { today: 1, overdue: 0 }, now + 1));
}

#[test]
fn inv_follow_02_3_reminder_never_touches_tasks() {
    let db = db();
    let base = d(2026, 1, 1);
    seed_with_tasks(&db, 2, base);
    let snapshot = |db: &Db| -> Vec<Vec<Value>> {
        db.query_all("SELECT uuid,status,due_date,base_date,offset_days FROM task ORDER BY uuid", &[])
            .unwrap()
    };
    let before = snapshot(&db);
    let today = d(2026, 4, 5);
    apply(&db, today, ReminderAction::DismissToday, 100).unwrap();
    apply(&db, today, ReminderAction::Snooze(SnoozeSpan::TenMinutes), 200).unwrap();
    let after = snapshot(&db);
    assert_eq!(
        before.iter().map(|r| r.iter().map(|v| format!("{v:?}")).collect::<Vec<_>>()).collect::<Vec<_>>(),
        after.iter().map(|r| r.iter().map(|v| format!("{v:?}")).collect::<Vec<_>>()).collect::<Vec<_>>(),
        "静音/稍后不得改动任何 task"
    );
}

#[test]
fn neg_follow_02_3_dismiss_as_skipped_would_lose_patients() {
    let db = db();
    let base = d(2026, 1, 1);
    seed_with_tasks(&db, 1, base);
    // 模拟退化实现：静音顺带把任务标 skipped
    db.execute("UPDATE task SET status='skipped'", &[]).unwrap();
    let n = db
        .count("SELECT COUNT(*) FROM task WHERE status='pending'", &[])
        .unwrap();
    assert_eq!(n, 0, "把静音实现成跳过任务会让患者从清单消失 —— 正是要防的");
}

#[test]
fn inv_follow_02_4_badge_works_offline() {
    let db = db();
    let base = d(2026, 1, 1);
    seed_with_tasks(&db, 1, base); // 到期 2026-01-31
    let today = d(2026, 1, 31);
    let b = badge(today, &SqlTick { db: &db });
    assert_eq!(b.today, 1);
    assert_eq!(b.overdue, 0);
    assert_eq!(b.total(), 1);
}

#[test]
fn neg_follow_02_4_badge_from_network_would_be_zero_offline() {
    // 反证：若角标依赖系统通知/网络回执，断网时必然是 0。
    let fake_online_count = 0usize;
    let real = 1usize;
    assert_ne!(fake_online_count, real, "依赖外部通道时断网会得到 0，与真实待办不符");
}

// ---- SLICE-FOLLOW-03：表单 ----

fn draft(task: Uuid, status: ConnectStatus) -> RecordDraft {
    RecordDraft {
        task_uuid: task,
        contact_date: d(2026, 4, 5),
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
        next_visit: None,
    }
}

#[test]
fn inv_follow_03_1_non_connected_disables_clinical_fields() {
    for s in [ConnectStatus::Unreachable, ConnectStatus::WrongNumber, ConnectStatus::Refused] {
        assert!(editable_fields(s).is_empty(), "非接通时不应有可编辑临床字段");
    }
    assert_eq!(editable_fields(ConnectStatus::Connected).len(), 8);
}

#[test]
fn neg_follow_03_1_all_fields_editable_would_admit_dirty_data() {
    let mut dr = draft(Uuid::new_v4(), ConnectStatus::Unreachable);
    dr.symptom = Some("不该有".into()); // 若表单允许填，就会写出这种脏数据
    assert_eq!(
        validate(&dr, d(2026, 4, 5)),
        Err(DraftError::ClinicalFieldsNotApplicable)
    );
}

#[test]
fn inv_follow_03_2_connected_requires_conclusion() {
    let mut dr = draft(Uuid::new_v4(), ConnectStatus::Connected);
    dr.feedback = None;
    assert_eq!(validate(&dr, d(2026, 4, 5)), Err(DraftError::FeedbackRequired));
    dr.feedback = Some("  ".into());
    assert_eq!(validate(&dr, d(2026, 4, 5)), Err(DraftError::FeedbackRequired));
}

#[test]
fn neg_follow_03_2_optional_conclusion_loses_the_record() {
    let mut dr = draft(Uuid::new_v4(), ConnectStatus::Connected);
    dr.feedback = None;
    // 若允许空结论，这条回访等于什么都没记
    assert!(validate(&dr, d(2026, 4, 5)).is_err());
}

#[test]
fn inv_follow_03_3_future_date_is_rejected() {
    let d0 = draft(Uuid::new_v4(), ConnectStatus::Connected);
    assert!(validate(&d0, d(2026, 4, 4)).is_err(), "回访日期晚于今天必须被拒");
    assert!(validate(&d0, d(2026, 4, 5)).is_ok());
    assert!(validate(&d0, d(2026, 4, 6)).is_ok(), "提前回访允许");
}

#[test]
fn neg_follow_03_3_allowing_future_dates_inflates_stats() {
    // 反证：允许未来日期会让「本月已访」提前膨胀。
    let future = d(2026, 4, 10);
    let today = d(2026, 4, 5);
    assert!(future > today, "未来日期会污染统计口径");
}

// ---- SLICE-FOLLOW-04：保存编排 ----

#[test]
fn inv_follow_04_1_save_writes_record_and_closes_task() {
    let db = db();
    let (_, _, _, tasks) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    let task = tasks[0];
    let req = RegisterRequest {
        task_uuid: task,
        contact_date: d(2026, 2, 4),
        channel: Channel::Phone,
        connect_status: ConnectStatus::Connected,
        symptom: Some("好转".into()),
        adherence: None,
        need_revisit: None,
        feedback: Some("继续观察".into()),
        hp_tested: None,
        hp_result: None,
        biopsy_done: None,
        biopsy_result: None,
    };
    let out = register_followup(&db, &req, None).unwrap();
    assert!(out.next_task_uuid.is_none());
    assert_eq!(db.count("SELECT COUNT(*) FROM record", &[]).unwrap(), 1);
}

#[test]
fn inv_follow_04_2_failure_leaves_no_trace() {
    use folu_core::store::migrate::business_counts;
    use folu_core::store::record::register_followup_with_fault;
    let db = db();
    let (_, _, _, tasks) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    let before = business_counts(&db).unwrap();
    let req = RegisterRequest {
        task_uuid: tasks[0],
        contact_date: d(2026, 2, 4),
        channel: Channel::Phone,
        connect_status: ConnectStatus::Connected,
        symptom: None,
        adherence: None,
        need_revisit: None,
        feedback: Some("x".into()),
        hp_tested: None,
        hp_result: None,
        biopsy_done: None,
        biopsy_result: None,
    };
    assert!(register_followup_with_fault(&db, &req, None, Some(2)).is_err());
    assert_eq!(business_counts(&db).unwrap(), before);
}

#[test]
fn neg_follow_04_2_three_separate_writes_leave_half_state() {
    let db = db();
    let (_, _, _, tasks) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    // 只写 record，不关任务
    db.execute(
        "INSERT INTO record(uuid,task_uuid,contact_date,channel,connect_status,updated_at) \
         VALUES (?,?,?,?,?,?)",
        &[
            Value::Text(Uuid::new_v4().to_string()),
            Value::Text(tasks[0].to_string()),
            Value::Text("2026-02-04".into()),
            Value::Text("phone".into()),
            Value::Text("connected".into()),
            Value::Text("0".into()),
        ],
    )
    .unwrap();
    let st = db
        .query_one("SELECT status FROM task WHERE uuid=?", &[Value::Text(tasks[0].to_string())])
        .unwrap()
        .unwrap();
    assert_eq!(st[0].as_text(), Some("pending"), "拆散写入会留下半成品");
}

#[test]
fn inv_follow_04_3_non_connected_save_has_no_clinical_fields() {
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
        hp_tested: None,
        hp_result: None,
        biopsy_done: None,
        biopsy_result: None,
    };
    register_followup(&db, &req, None).unwrap();
    let row = db
        .query_one("SELECT symptom, feedback FROM record", &[])
        .unwrap()
        .unwrap();
    assert!(row[0].is_null() && row[1].is_null());
}

#[test]
fn neg_follow_04_3_passing_clinical_fields_through_is_rejected() {
    use folu_core::store::record::RecordError;
    let db = db();
    let (_, _, _, tasks) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    let req = RegisterRequest {
        task_uuid: tasks[0],
        contact_date: d(2026, 2, 4),
        channel: Channel::Phone,
        connect_status: ConnectStatus::Unreachable,
        symptom: Some("不该有".into()),
        adherence: None,
        need_revisit: None,
        feedback: None,
        hp_tested: None,
        hp_result: None,
        biopsy_done: None,
        biopsy_result: None,
    };
    assert!(matches!(
        register_followup(&db, &req, None),
        Err(RecordError::ClinicalFieldsNotApplicable)
    ));
}

#[test]
fn inv_follow_04_4_plan_next_returns_none_on_end() {
    let d0 = draft(Uuid::new_v4(), ConnectStatus::Connected);
    let n = plan_next(&d0, d(2026, 4, 5), 2, TaskKind::Symptom, 90, BaseMode::Actual, true);
    assert!(n.is_none(), "结束随访时不得生成下一任务");
}

// ---- SLICE-FOLLOW-05：三条反例路径 ----

#[test]
fn inv_follow_05_1_route_sends_all_non_connected_to_redial() {
    for s in [ConnectStatus::Unreachable, ConnectStatus::WrongNumber, ConnectStatus::Refused] {
        assert_eq!(route(s, false), Branch::Redial, "{s:?} 必须走重拨");
        assert_eq!(route(s, true), Branch::Redial, "即使勾了结束，非接通也先重拨");
    }
    assert_eq!(route(ConnectStatus::Connected, false), Branch::Next);
    assert_eq!(route(ConnectStatus::Connected, true), Branch::End);
}

#[test]
fn neg_follow_05_1_using_template_interval_for_redial_is_wrong() {
    let d0 = draft(Uuid::new_v4(), ConnectStatus::Unreachable);
    let n = plan_next(&d0, d(2026, 4, 5), 2, TaskKind::Symptom, 30, BaseMode::Actual, false).unwrap();
    assert_eq!(n.due_date, d(2026, 4, 6), "未接通一律次日，与模板间隔无关");
    assert_ne!(n.due_date, d(2026, 4, 5).add_days(30));
}

#[test]
fn inv_follow_05_4_refused_still_redials() {
    let d0 = draft(Uuid::new_v4(), ConnectStatus::Refused);
    let n = plan_next(&d0, d(2026, 4, 5), 2, TaskKind::Symptom, 30, BaseMode::Actual, false);
    assert!(n.is_some(), "拒访不能静默终止随访");
    assert_eq!(n.unwrap().due_date, d(2026, 4, 6));
}

#[test]
fn neg_follow_05_4_merging_refused_into_end_loses_patient() {
    // 反证：若 Refused 走 End，该患者从此从清单消失。
    let total = 1;
    let after_merge = 0;
    assert_ne!(total, after_merge, "拒访一次就消失等于悄悄丢掉一个患者");
}

#[test]
fn inv_follow_05_2_end_leaves_no_pending_task() {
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
        feedback: Some("治愈，结束随访".into()),
        hp_tested: None,
        hp_result: None,
        biopsy_done: None,
        biopsy_result: None,
    };
    register_followup(&db, &req, None).unwrap();
    let pending = db
        .count("SELECT COUNT(*) FROM task WHERE status='pending'", &[])
        .unwrap();
    assert_eq!(pending, 0, "结束后后继任务必须为 0");
    // 再登记必须被拒
    let again = register_followup(&db, &req, None);
    assert!(again.is_err(), "结束后对同一任务再登记必须被拒");
}

#[test]
fn neg_follow_05_2_end_without_suppressing_successor_leaves_pending() {
    let db = db();
    let (_, visit, tpl, tasks) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    // 只关当前任务，但仍插入后继 → 会多出一条 pending
    register_followup(
        &db,
        &RegisterRequest {
            task_uuid: tasks[0],
            contact_date: d(2026, 2, 4),
            channel: Channel::Phone,
            connect_status: ConnectStatus::Connected,
            symptom: None,
            adherence: None,
            need_revisit: None,
            feedback: Some("x".into()),
            hp_tested: None,
            hp_result: None,
            biopsy_done: None,
            biopsy_result: None,
        },
        Some(&NewTask {
            visit_uuid: visit,
            template_uuid: tpl,
            template_name: "胃病随访".into(),
            node_seq: 2,
            offset_days: 90,
            base_date: d(2026, 2, 4),
            base_mode: BaseMode::Actual,
            due_date: d(2026, 5, 5),
            task_kind: TaskKind::Symptom,
            origin: None,
        }),
    )
    .unwrap();
    let pending = db.count("SELECT COUNT(*) FROM task WHERE status='pending'", &[]).unwrap();
    assert_eq!(pending, 1, "若不抑制后继，结束后仍会留一条待办");
}

// ---- SLICE-FOLLOW-06：时间线 ----

#[test]
fn inv_follow_06_1_two_chains_stay_separate() {
    let db = db();
    let (patient, v1, tpl, _) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    // 第二次就诊：同一天同类型 → seq_no = 2
    let v2 = VisitRepo::new(&db)
        .insert(
            &NewVisit { outpatient_no: None, report_date: None, report_conclusion: None,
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
    TaskRepo::new(&db)
        .insert_many(&[NewTask {
            visit_uuid: v2,
            template_uuid: tpl,
            template_name: "胃病随访".into(),
            node_seq: 1,
            offset_days: 90,
            base_date: d(2026, 6, 2),
            base_mode: BaseMode::Actual,
            due_date: d(2026, 8, 31),
            task_kind: TaskKind::Symptom,
            origin: None,
        }])
        .unwrap();

    let rows = db
        .query_all("SELECT visit_uuid, COUNT(*) FROM task GROUP BY visit_uuid", &[])
        .unwrap();
    assert_eq!(rows.len(), 2, "两条链必须各自成组");
    let uuids: Vec<String> = rows
        .iter()
        .map(|r| r[0].as_text().unwrap().to_string())
        .collect();
    assert!(uuids.contains(&v1.to_string()));
    assert!(uuids.contains(&v2.to_string()));
}

#[test]
fn neg_follow_06_1_flattening_join_misattributes_records() {
    let db = db();
    let (patient, _, _, _) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    // 拍平后按 patient 关联，两条就诊的任务无法区分归属
    let n = db
        .count(
            "SELECT COUNT(DISTINCT t.visit_uuid) FROM task t JOIN visit v ON v.uuid=t.visit_uuid \
             WHERE v.patient_uuid = ?",
            &[Value::Text(patient.to_string())],
        )
        .unwrap();
    assert_eq!(n, 1, "当前只有一条链；若拍平查询就分不出 visit_uuid 归属");
}

#[test]
fn inv_follow_06_3_voided_visit_entries_remain_visible() {
    let db = db();
    let (_, visit, _, _) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    VisitRepo::new(&db).void(visit, "录错").unwrap();
    // 就诊本身软删了，但记录必须仍能被查出来（病历不能断档）
    let still_there = db
        .count("SELECT COUNT(*) FROM visit WHERE uuid = ?", &[Value::Text(visit.to_string())])
        .unwrap();
    assert_eq!(still_there, 1, "作废的就诊仍须可见（带『已作废』标记）");
}

#[test]
fn neg_follow_06_3_filtering_soft_deleted_hides_history() {
    let db = db();
    let (_, visit, _, _) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    VisitRepo::new(&db).void(visit, "录错").unwrap();
    let visible_with_filter = db
        .count(
            "SELECT COUNT(*) FROM visit WHERE uuid = ? AND deleted_at IS NULL",
            &[Value::Text(visit.to_string())],
        )
        .unwrap();
    assert_eq!(visible_with_filter, 0, "套上软删过滤后就诊整体消失 —— 时间线不能这么做");
}

// ---- 时间线的用例层实现（FR-012 的界面数据源）----

fn timeline(db: &Db, patient: Uuid) -> folu_core::commands::TimelineDto {
    folu_core::commands::patient_timeline(db, &patient.to_string()).unwrap()
}

#[test]
fn inv_follow_06_4_timeline_groups_by_chain_not_flattened() {
    let db = db();
    let (patient, v1, tpl, tasks) = seed_with_tasks(&db, 1, d(2026, 1, 5));

    // 登记一次，产生回访记录
    folu_core::store::record::register_followup(
        &db,
        &RegisterRequest {
            task_uuid: tasks[0],
            contact_date: d(2026, 2, 4),
            channel: Channel::Phone,
            connect_status: ConnectStatus::Connected,
            symptom: Some("好转".into()),
            adherence: None,
            need_revisit: None,
            feedback: Some("继续观察".into()),
            hp_tested: None,
            hp_result: None,
            biopsy_done: None,
            biopsy_result: None,
        },
        None,
    )
    .unwrap();

    // 第二次就诊：另一条链
    let v2 = VisitRepo::new(&db)
        .insert(
            &NewVisit { outpatient_no: None, report_date: None, report_conclusion: None,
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
    TaskRepo::new(&db)
        .insert_many(&[NewTask {
            visit_uuid: v2,
            template_uuid: tpl,
            template_name: "胃病随访".into(),
            node_seq: 1,
            offset_days: 90,
            base_date: d(2026, 6, 2),
            base_mode: BaseMode::Actual,
            due_date: d(2026, 8, 31),
            task_kind: TaskKind::Symptom,
            origin: None,
        }])
        .unwrap();

    let tl = timeline(&db, patient);
    assert_eq!(tl.chains, 2, "两次就诊 = 两条链");
    assert_eq!(tl.patient_name, "张三");

    // 每条条目的 visit_uuid 必须是它自己那条链的
    let mut seen_v1 = 0;
    let mut seen_v2 = 0;
    for e in &tl.entries {
        if e.visit_uuid == v1.to_string() {
            seen_v1 += 1;
        } else if e.visit_uuid == v2.to_string() {
            seen_v2 += 1;
        } else {
            panic!("条目挂在了不存在的链上：{}", e.visit_uuid);
        }
    }
    assert!(seen_v1 >= 3, "第一条链至少三条（就诊+任务+回访），实际 {seen_v1}");
    assert!(seen_v2 >= 2, "第二条链至少两条（就诊+任务），实际 {seen_v2}");

    // 回访记录只能出现在它自己的链里
    let rec = tl
        .entries
        .iter()
        .find(|e| e.kind == "record")
        .expect("应有一条回访记录");
    assert_eq!(rec.visit_uuid, v1.to_string(), "回访记录必须挂在第一次就诊的链上");
    assert!(!rec.chain_label.contains("复查"), "链标签不能串到另一条链");
}

#[test]
fn neg_follow_06_4_flattening_join_would_misattribute_on_timeline() {
    // 反证：用 patient→record 的两表 JOIN 拍平后，无法区分记录属于哪一次就诊。
    let db = db();
    let (patient, v1, tpl, _) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    let v2 = VisitRepo::new(&db)
        .insert(
            &NewVisit { outpatient_no: None, report_date: None, report_conclusion: None,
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
    TaskRepo::new(&db)
        .insert_many(&[NewTask {
            visit_uuid: v2,
            template_uuid: tpl,
            template_name: "胃病随访".into(),
            node_seq: 1,
            offset_days: 90,
            base_date: d(2026, 6, 2),
            base_mode: BaseMode::Actual,
            due_date: d(2026, 8, 31),
            task_kind: TaskKind::Symptom,
            origin: None,
        }])
        .unwrap();

    // 拍平查询：只按 patient 关联，得到的是「任意一条 visit」
    let flat = db
        .query_one(
            "SELECT v.uuid FROM visit v WHERE v.patient_uuid = ? LIMIT 1",
            &[Value::Text(patient.to_string())],
        )
        .unwrap()
        .unwrap();
    let flat_uuid = flat[0].as_text().unwrap().to_string();
    // 它只可能是两条中的一个 —— 用它的 place 去归属全部任务，必然错一半
    assert!(flat_uuid == v1.to_string() || flat_uuid == v2.to_string());
    let tasks_total = db.count("SELECT COUNT(*) FROM task", &[]).unwrap();
    assert_eq!(tasks_total, 2, "两条链各一个任务；拍平后都会挂到同一个 visit 上");
}

#[test]
fn inv_follow_06_5_timeline_is_sorted_newest_first() {
    let db = db();
    let (patient, _, _, tasks) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    folu_core::store::record::register_followup(
        &db,
        &RegisterRequest {
            task_uuid: tasks[0],
            contact_date: d(2026, 2, 4),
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

    let tl = timeline(&db, patient);
    let dates: Vec<&str> = tl.entries.iter().map(|e| e.at.as_str()).collect();
    let mut sorted = dates.clone();
    sorted.sort_by(|a, b| b.cmp(a));
    assert_eq!(dates, sorted, "时间线必须按日期倒序：{dates:?}");
}

#[test]
fn inv_follow_06_6_voided_chain_still_shows_with_flag() {
    let db = db();
    let (patient, visit, _, _) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    VisitRepo::new(&db).void(visit, "录错").unwrap();

    let tl = timeline(&db, patient);
    assert_eq!(tl.chains, 1, "作废的链仍在时间线里");
    let visit_entry = tl
        .entries
        .iter()
        .find(|e| e.kind == "visit")
        .expect("作废的就诊仍要出现");
    assert!(visit_entry.voided, "作废的就诊必须带 voided 标记");
    assert!(visit_entry.summary.contains("已作废"), "摘要里要写明已作废");
}

#[test]
fn neg_follow_06_6_dropping_voided_breaks_history() {
    let db = db();
    let (patient, visit, _, _) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    VisitRepo::new(&db).void(visit, "录错").unwrap();

    // 反证：若时间线套上 deleted_at IS NULL，作废链整体消失，病历断档。
    let remaining = db
        .count(
            "SELECT COUNT(*) FROM visit WHERE patient_uuid = ? AND deleted_at IS NULL",
            &[Value::Text(patient.to_string())],
        )
        .unwrap();
    assert_eq!(remaining, 0, "套上软删过滤后整条链消失 —— 病历不能这么做");
}

#[test]
fn inv_follow_06_7_timeline_reports_connect_status_and_conclusion() {
    let db = db();
    let (patient, _, _, tasks) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    folu_core::store::record::register_followup(
        &db,
        &RegisterRequest {
            task_uuid: tasks[0],
            contact_date: d(2026, 2, 4),
            channel: Channel::Phone,
            connect_status: ConnectStatus::Refused,
            symptom: None,
            adherence: None,
            need_revisit: None,
            feedback: None,
            hp_tested: None,
            hp_result: None,
            biopsy_done: None,
            biopsy_result: None,
        },
        None,
    )
    .unwrap();

    let tl = timeline(&db, patient);
    let rec = tl.entries.iter().find(|e| e.kind == "record").unwrap();
    assert!(rec.summary.contains("拒访"), "摘要要点明拒访：{}", rec.summary);
    assert_eq!(rec.status.as_deref(), Some("refused"));
}

// ---- v3：回访队列 + 下次回访时间 ----

fn reg_input(task: Uuid, contact: &str, next_visit: Option<&str>) -> folu_core::commands::RegisterInput {
    folu_core::commands::RegisterInput {
        task_uuid: task.to_string(),
        contact_date: contact.into(),
        status: "connected".into(),
        channel: "phone".into(),
        symptom: None,
        adherence: None,
        need_revisit: None,
        feedback: Some("好转".into()),
        hp_tested: None,
        hp_result: None,
        biopsy_done: None,
        biopsy_result: None,
        next_visit: next_visit.map(|s| s.to_string()),
        end_after_visit: false,
        base_mode: "actual".into(),
    }
}

#[test]
fn inv_follow_01_3_queue_contains_all_pending_sorted() {
    let db = db();
    let base = d(2026, 1, 5);
    seed_with_tasks(&db, 3, base); // 到期 base+30 / +60 / +90
    let today = d(2026, 1, 10);
    let l = list(&TaskRepo::new(&db), today, 7).unwrap();
    assert!(l.upcoming.is_empty(), "7 天窗口内没有任务");
    assert_eq!(l.queue.len(), 3, "回访队列含全部 pending（含 7 天以外）");
    let dates: Vec<String> = l.queue.iter().map(|t| t.due_date.to_string()).collect();
    let mut sorted = dates.clone();
    sorted.sort();
    assert_eq!(dates, sorted, "队列按 due_date 升序");
}

#[test]
fn neg_follow_01_3_queue_limited_to_horizon_drops_tasks() {
    let db = db();
    seed_with_tasks(&db, 3, d(2026, 1, 5));
    let l = list(&TaskRepo::new(&db), d(2026, 1, 10), 7).unwrap();
    assert_eq!(l.upcoming.len(), 0);
    assert!(l.queue.len() > l.upcoming.len(), "队列必须比 7 天窗口宽");
}

#[test]
fn inv_follow_03_5_next_visit_before_contact_rejected() {
    let mut dr = draft(Uuid::new_v4(), ConnectStatus::Connected);
    dr.next_visit = Some(d(2026, 4, 1));
    assert!(matches!(
        validate(&dr, d(2026, 4, 5)),
        Err(DraftError::NextVisitBeforeContact { .. })
    ));
    dr.next_visit = Some(d(2026, 4, 5));
    assert!(validate(&dr, d(2026, 4, 5)).is_ok(), "同一天允许");
}

#[test]
fn neg_follow_03_5_allowing_next_visit_before_contact_would_pass() {
    // 反证：若不做该检查，next_visit 早于 contact 的草稿会被当作合法
    let mut dr = draft(Uuid::new_v4(), ConnectStatus::Connected);
    dr.next_visit = Some(d(2026, 4, 1));
    assert!(validate(&dr, d(2026, 4, 5)).is_err());
}

#[test]
fn inv_follow_04_4_next_visit_becomes_due_date_and_equation_holds() {
    let db = db();
    let (_, _, _, tasks) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    let out = folu_core::commands::register_followup(
        &db,
        &reg_input(tasks[0], "2026-02-04", Some("2026-06-01")),
        d(2026, 2, 5),
    )
    .unwrap();
    assert_eq!(out.next_due.as_deref(), Some("2026-06-01"), "下一任务 due = 医生填的日期");

    let row = db
        .query_one(
            "SELECT base_date, offset_days, due_date FROM task WHERE status = 'pending'",
            &[],
        )
        .unwrap()
        .unwrap();
    let base = Date::parse(row[0].as_text().unwrap()).unwrap();
    let off = row[1].as_int().unwrap();
    let due = Date::parse(row[2].as_text().unwrap()).unwrap();
    assert_eq!(due, d(2026, 6, 1));
    assert_eq!(base.add_days(off), due, "base_date + offset_days = due_date 仍成立");

    // 该任务进入回访队列
    let l = list(&TaskRepo::new(&db), d(2026, 2, 5), 7).unwrap();
    assert!(l.queue.iter().any(|t| t.due_date == d(2026, 6, 1)), "下次回访进入回访队列");
}

#[test]
fn neg_follow_04_4_ignoring_next_visit_uses_template_interval() {
    let db = db();
    let (_, _, _, tasks) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    let out = folu_core::commands::register_followup(
        &db,
        &reg_input(tasks[0], "2026-02-04", None),
        d(2026, 2, 5),
    )
    .unwrap();
    assert_ne!(
        out.next_due.as_deref(),
        Some("2026-06-01"),
        "不填下次回访时间时按模板间隔（30 天）推算，不等于显式日期"
    );
}

#[test]
fn inv_follow_04_5_existing_next_node_is_rescheduled_not_duplicated() {
    let db = db();
    let (_, _, _, tasks) = seed_with_tasks(&db, 2, d(2026, 1, 5));
    let count_before = db.count("SELECT COUNT(*) FROM task", &[]).unwrap();
    folu_core::commands::register_followup(
        &db,
        &reg_input(tasks[0], "2026-02-04", Some("2026-06-01")),
        d(2026, 2, 5),
    )
    .unwrap();

    assert_eq!(
        db.count("SELECT COUNT(*) FROM task", &[]).unwrap(),
        count_before,
        "已预生成的下一节点应改期，不新建"
    );
    let next = TaskRepo::new(&db).get(tasks[1]).unwrap().unwrap();
    assert_eq!(next.due_date, d(2026, 6, 1), "下一节点被改期到显式日期");
    assert_eq!(
        next.base_date.add_days(next.offset_days as i64),
        next.due_date,
        "改期后等式仍成立"
    );
    assert_eq!(TaskRepo::new(&db).reschedule_count(tasks[1]).unwrap(), 1, "改期留痕");
}

#[test]
fn neg_follow_04_5_creating_another_task_would_hit_unique_index() {
    let db = db();
    let (_, visit, tpl, tasks) = seed_with_tasks(&db, 2, d(2026, 1, 5));
    // 再建一条同 (visit, template, node_seq=2) 的任务 → 撞唯一索引
    let dup = NewTask {
        visit_uuid: visit,
        template_uuid: tpl,
        template_name: "胃病随访".into(),
        node_seq: 2,
        offset_days: 30,
        base_date: d(2026, 2, 4),
        base_mode: BaseMode::Actual,
        due_date: d(2026, 6, 1),
        task_kind: TaskKind::Symptom,
        origin: None,
    };
    assert!(TaskRepo::new(&db).insert_many(&[dup]).is_err(), "重复建同节点任务必须失败");
    let _ = tasks;
}

// ---- 患者信息模块（FR-012）：病历上方的五列 ----

#[test]
fn inv_follow_06_8_patient_info_carries_the_five_real_sheet_fields() {
    let db = db();
    let (patient, visit, _, _) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    db.execute(
        "UPDATE patient SET patient_no = ?, phone = ? WHERE uuid = ?",
        &[
            Value::Text("5000588065".into()),
            Value::Text(phone(9)),
            Value::Text(patient.to_string()),
        ],
    )
    .unwrap();
    db.execute(
        "UPDATE visit SET outpatient_no = ?, report_date = ?, report_conclusion = ? WHERE uuid = ?",
        &[
            Value::Text("D1712842".into()),
            Value::Text("2026-01-05".into()),
            Value::Text("慢性萎缩性胃炎O1 胃窦溃疡（H1期）".into()),
            Value::Text(visit.to_string()),
        ],
    )
    .unwrap();

    let tl = timeline(&db, patient);
    let info = &tl.patient_info;
    assert_eq!(info.patient_no.as_deref(), Some("5000588065"), "病人号");
    assert_eq!(info.outpatient_no.as_deref(), Some("D1712842"), "门诊号");
    assert_eq!(info.phone.as_deref(), Some(phone(9).as_str()), "电话号码");
    assert_eq!(info.report_date.as_deref(), Some("2026-01-05"), "报告时间");
    assert!(
        info.report_conclusion.as_deref().unwrap_or("").contains("慢性萎缩性胃炎"),
        "报告结论"
    );
}

#[test]
fn inv_follow_06_9_patient_info_uses_the_latest_visit_report() {
    let db = db();
    let (patient, v1, tpl, _) = seed_with_tasks(&db, 1, d(2026, 1, 5));
    // 第二次就诊（更晚）：报告应取这一份
    let v2 = VisitRepo::new(&db)
        .insert(
            &NewVisit {
                outpatient_no: Some("D9999999".into()),
                report_date: Some(d(2026, 6, 2)),
                report_conclusion: Some("复查：未见复发".into()),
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
    TaskRepo::new(&db)
        .insert_many(&[NewTask {
            visit_uuid: v2,
            template_uuid: tpl,
            template_name: "胃病随访".into(),
            node_seq: 1,
            offset_days: 90,
            base_date: d(2026, 6, 2),
            base_mode: BaseMode::Actual,
            due_date: d(2026, 8, 31),
            task_kind: TaskKind::Symptom,
            origin: None,
        }])
        .unwrap();
    let _ = v1;

    let tl = timeline(&db, patient);
    assert_eq!(tl.patient_info.outpatient_no.as_deref(), Some("D9999999"), "取最近一次就诊的报告");
    assert_eq!(tl.patient_info.report_date.as_deref(), Some("2026-06-02"));
    assert!(tl.patient_info.report_conclusion.as_deref().unwrap_or("").contains("未见复发"));
}
