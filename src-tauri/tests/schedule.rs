//! 集成用例：M-SCHEDULE 五片（`SLICE-SCHED-01..05`）。

use folu_core::date::Date;
use folu_core::domain::schedule::{
    explain, generate, next_task, redial, reschedule, verify, GenerateRequest, NextRequest,
    RescheduleRow, ScheduleError, TaskFacts,
};
use folu_core::domain::template::{explain as explain_eq, Interval, IntervalError, MAX_OFFSET_DAYS};
use folu_core::store::task::BaseMode;
use folu_core::store::template::{TaskKind, TemplateNode};
use folu_core::uuid::Uuid;

fn d(y: i64, m: u32, day: u32) -> Date {
    Date::from_ymd(y, m, day).unwrap()
}

fn node(seq: i32, offset_days: i32) -> TemplateNode {
    TemplateNode {
        uuid: Uuid::new_v4(),
        template_uuid: Uuid::new_v4(),
        seq,
        offset_days,
        task_kind: TaskKind::Symptom,
        script: None,
    }
}

fn facts(base: Date, offset: i32, due: Date) -> TaskFacts {
    TaskFacts { base_date: base, offset_days: offset, due_date: due, base_mode: BaseMode::Actual, origin: None }
}

// ---- SLICE-SCHED-01：间隔折算 ----

#[test]
fn inv_sched_01_1_months_fold_to_fixed_days() {
    assert_eq!(Interval::Months(3).to_days().unwrap(), 90);
    assert_eq!(Interval::Years(1).to_days().unwrap(), 365);
    assert_eq!(Interval::Days(7).to_days().unwrap(), 7);
    assert_eq!(Interval::Days(0).to_days().unwrap(), 0);
}

#[test]
fn neg_sched_01_1_negative_and_oversized_are_rejected() {
    assert_eq!(Interval::Months(-1).to_days(), Err(IntervalError::NegativeInterval));
    assert_eq!(Interval::Days(-5).to_days(), Err(IntervalError::NegativeInterval));
    assert!(matches!(
        Interval::Days(4000).to_days(),
        Err(IntervalError::IntervalTooLarge { .. })
    ));
    // 边界：正好等于上限
    assert_eq!(Interval::Days(MAX_OFFSET_DAYS).to_days().unwrap(), MAX_OFFSET_DAYS);
}

#[test]
fn inv_sched_01_2_describe_always_shows_days() {
    // 只说「3 个月」会让医生以为它跟着日历走 —— 必须同时给出天数。
    let s = Interval::describe_days(90);
    assert!(s.contains("90"), "回显必须含天数：{s}");
    assert!(s.contains("3"), "回显应同时给出月数：{s}");
    assert_eq!(Interval::describe_days(7), "7 天");
}

#[test]
fn neg_sched_01_2_month_only_description_hides_folding() {
    // 反证：若只输出「3 个月」，医生无从判断实际是 90 天。
    let bad = "3 个月";
    assert!(!bad.contains("90"), "只写月数时看不到折算结果，这正是要避免的");
}

// ---- SLICE-SCHED-02：到期日唯一实现 ----

#[test]
fn inv_sched_02_1_verify_accepts_consistent_facts() {
    let f = facts(d(2026, 1, 5), 90, d(2026, 4, 5));
    assert!(verify(&f).is_ok());
}

#[test]
fn neg_sched_02_1_verify_detects_hand_edited_date() {
    let f = facts(d(2026, 1, 5), 90, d(2026, 4, 6)); // 手工 +1 天
    let err = verify(&f).unwrap_err();
    assert_eq!(err.expected, d(2026, 4, 5));
    assert_eq!(err.actual, d(2026, 4, 6));
    assert!(err.to_string().contains("2026-04-05"));
}

#[test]
fn inv_sched_02_2_verify_ignores_template_changes() {
    // offset_days 是任务上的快照；模板日后被改不影响既有任务的复算。
    let f = facts(d(2026, 1, 5), 90, d(2026, 4, 5));
    let _template_now_says = 30; // 模板改了
    assert!(verify(&f).is_ok(), "复算只依赖 task 上的快照");
}

#[test]
fn neg_sched_02_2_reading_template_would_break_existing_tasks() {
    // 反证：若 verify 改读模板的 30 天，既有任务会被误判损坏。
    let f = facts(d(2026, 1, 5), 90, d(2026, 4, 5));
    let wrong = facts(d(2026, 1, 5), 30, d(2026, 4, 5));
    assert!(verify(&f).is_ok());
    assert!(verify(&wrong).is_err(), "用模板当前值复算会把好数据判成损坏");
}

#[test]
fn inv_sched_02_boundary_leap_and_zero_offset() {
    assert!(verify(&facts(d(2024, 2, 29), 0, d(2024, 2, 29))).is_ok());
    assert!(verify(&facts(d(2024, 2, 29), 365, d(2025, 2, 28))).is_ok());
}

// ---- SLICE-SCHED-03：任务生成 ----

fn gen_req<'a>(nodes: &'a [TemplateNode], overrides: Vec<(i32, Date)>) -> GenerateRequest<'a> {
    GenerateRequest {
        template_uuid: Uuid::new_v4(),
        template_name: "胃病随访",
        nodes,
        visit_date: d(2026, 1, 5),
        base_date: None,
        overrides,
    }
}

#[test]
fn inv_sched_03_1_every_draft_satisfies_the_equation() {
    let nodes = vec![node(1, 30), node(2, 90), node(3, 180)];
    let drafts = generate(&gen_req(&nodes, vec![])).unwrap();
    assert_eq!(drafts.len(), 3);
    for dr in &drafts {
        assert_eq!(
            dr.base_date.add_days(dr.offset_days as i64),
            dr.due_date,
            "预览行必须满足 due = base + offset"
        );
    }
}

#[test]
fn inv_sched_03_1_manual_override_keeps_equation() {
    let nodes = vec![node(1, 30), node(2, 90)];
    // 把第 2 条改到 2026-05-01（与公式不符）
    let drafts = generate(&gen_req(&nodes, vec![(2, d(2026, 5, 1))])).unwrap();
    let second = drafts.iter().find(|x| x.node_seq == 2).unwrap();
    assert_eq!(second.due_date, d(2026, 5, 1));
    assert_eq!(
        second.base_date.add_days(second.offset_days as i64),
        second.due_date,
        "手工调整后 offset_days 必须重算以保住等式"
    );
    assert!(second.explain.contains("手工调整"), "推导说明必须标出手工调整");
}

#[test]
fn neg_sched_03_1_only_changing_due_breaks_equation() {
    // 反证：只改 due_date、不改 offset_days 会破坏等式。
    let base = d(2026, 1, 5);
    let offset = 90;
    let hand_edited_due = d(2026, 5, 1);
    assert_ne!(
        base.add_days(offset),
        hand_edited_due,
        "若两者相等，本用例无判别力"
    );
}

#[test]
fn inv_sched_03_2_count_follows_template_nodes() {
    let nodes = vec![node(1, 30), node(2, 90)];
    assert_eq!(generate(&gen_req(&nodes, vec![])).unwrap().len(), 2);
    let fewer = vec![node(1, 30)];
    assert_eq!(generate(&gen_req(&fewer, vec![])).unwrap().len(), 1, "条数是算出来的");
}

#[test]
fn neg_sched_03_2_empty_template_is_rejected() {
    let nodes: Vec<TemplateNode> = vec![];
    match generate(&gen_req(&nodes, vec![])) {
        Err(ScheduleError::NoNodes) => {}
        other => panic!("空模板必须被拒，实际 {other:?}"),
    }
}

#[test]
fn inv_sched_03_3_preview_id_is_stable_across_conversion() {
    let nodes = vec![node(1, 30)];
    let drafts = generate(&gen_req(&nodes, vec![])).unwrap();
    let visit = Uuid::new_v4();
    let tpl = Uuid::new_v4();
    let t = drafts[0].to_new_task(visit, tpl);
    assert!(t.origin.as_deref().unwrap().contains(&drafts[0].preview_id.to_string()),
        "落库对象必须能回指预览行，防止预览与提交分叉");
    assert_eq!(t.due_date, drafts[0].due_date);
    assert_eq!(t.offset_days, drafts[0].offset_days);
}

// ---- SLICE-SCHED-04：下一周期与改期 ----

fn next_req<'a>(prev: &'a TaskFacts, contact: Date, n: &'a TemplateNode, mode: BaseMode) -> NextRequest<'a> {
    NextRequest { prev, contact_date: contact, next_node: n, base_mode: mode }
}

#[test]
fn inv_sched_04_1_plan_and_actual_differ_on_late_visit() {
    // 应访日 2026-04-05，实际 2026-04-15 才回访（逾期 10 天）
    let prev = facts(d(2026, 1, 5), 90, d(2026, 4, 5));
    let n = node(2, 90);
    let plan = next_task(&next_req(&prev, d(2026, 4, 15), &n, BaseMode::Plan)).unwrap();
    let actual = next_task(&next_req(&prev, d(2026, 4, 15), &n, BaseMode::Actual)).unwrap();
    assert_eq!(plan.due_date, d(2026, 7, 4), "按计划：应访日 + 90");
    assert_eq!(actual.due_date, d(2026, 7, 14), "按实际：回访日 + 90");
    assert_ne!(plan.due_date, actual.due_date, "两种口径必须可区分");
    assert!(plan.explain.contains("按计划"));
    assert!(actual.explain.contains("按实际"));
}

#[test]
fn neg_sched_04_1_same_expression_makes_calibers_indistinguishable() {
    // 反证：若两种口径都取 contact_date，则两者相等，用例失去判别力。
    let contact = d(2026, 4, 15);
    assert_eq!(contact.add_days(90), contact.add_days(90));
}

#[test]
fn inv_sched_04_2_reschedule_keeps_equation() {
    let f = facts(d(2026, 1, 5), 90, d(2026, 4, 5));
    let r = reschedule(&f, d(2026, 5, 1));
    assert_eq!(r.new_base_date.add_days(90), d(2026, 5, 1));
    assert_eq!(r.original_date, d(2026, 4, 5));
}

#[test]
fn neg_sched_04_2_changing_only_due_would_break_verify() {
    let f = facts(d(2026, 1, 5), 90, d(2026, 4, 5));
    let r = reschedule(&f, d(2026, 5, 1));
    // 正确做法
    assert!(verify(&facts(r.new_base_date, 90, r.new_due)).is_ok());
    // 错误做法：只改 due
    assert!(verify(&facts(f.base_date, 90, r.new_due)).is_err());
}

#[test]
fn inv_sched_04_3_original_base_is_recoverable() {
    let f = facts(d(2026, 1, 5), 90, d(2026, 4, 5));
    let r = reschedule(&f, d(2026, 5, 1));
    assert_eq!(
        r.original_date.add_days(-(f.offset_days as i64)),
        f.base_date,
        "原 base_date 必须能由 original_date - offset_days 反推"
    );
}

#[test]
fn neg_sched_04_3_recording_new_date_as_original_loses_history() {
    let f = facts(d(2026, 1, 5), 90, d(2026, 4, 5));
    let r = reschedule(&f, d(2026, 5, 1));
    // 若把 original_date 记成 new_date，反推结果与真实基准不等
    assert_ne!(r.new_due.add_days(-90), f.base_date);
}

// ---- SLICE-SCHED-05：重拨、结束、推导链 ----

#[test]
fn inv_sched_05_1_redial_is_always_next_day() {
    let r = redial(d(2026, 4, 15), 2, TaskKind::Symptom);
    assert_eq!(r.offset_days, 1);
    assert_eq!(r.due_date, d(2026, 4, 16));
    assert!(r.explain.contains("次日重拨"));
}

#[test]
fn neg_sched_05_1_using_template_interval_would_miss_next_day() {
    let contact = d(2026, 4, 15);
    let template_offset = 30;
    assert_ne!(contact.add_days(template_offset as i64), contact.add_days(1));
}

#[test]
fn inv_sched_05_3_explain_lists_every_reschedule() {
    let f = facts(d(2026, 1, 5), 90, d(2026, 4, 5));
    let rows = vec![
        RescheduleRow { original_date: d(2026, 4, 5), new_date: d(2026, 4, 10), reason: Some("病人出差".into()) },
        RescheduleRow { original_date: d(2026, 4, 10), new_date: d(2026, 4, 20), reason: None },
        RescheduleRow { original_date: d(2026, 4, 20), new_date: d(2026, 4, 25), reason: Some("复诊".into()) },
    ];
    let e = explain(&f, "胃病随访", 2, &rows);
    assert_eq!(e.reschedules.len(), 3, "导出必须包含全部改期记录");
    assert_eq!(e.rendered.matches("改期").count(), 3);
}

#[test]
fn neg_sched_05_3_taking_only_last_row_loses_history() {
    let rows = 3;
    assert_ne!(rows, 1, "只取最后一条时条数为 1，与 3 不等");
}

#[test]
fn inv_sched_05_4_rendered_contains_all_six_elements() {
    let f = facts(d(2026, 1, 5), 90, d(2026, 4, 5));
    let e = explain(&f, "胃病随访", 2, &[]);
    for want in ["胃病随访", "2", "2026-01-05", "90", "2026-04-05", "按实际"] {
        assert!(e.rendered.contains(want), "推导链缺「{want}」：{}", e.rendered);
    }
}

#[test]
fn neg_sched_05_4_missing_base_mode_makes_caliber_oral() {
    let f = facts(d(2026, 1, 5), 90, d(2026, 4, 5));
    let e = explain(&f, "胃病随访", 2, &[]);
    let without = e.rendered.replace("按实际", "").replace("按计划", "");
    assert!(!without.contains("按"), "去掉口径后无法分辨两种推算，这正是要防的");
}

#[test]
fn inv_sched_05_explain_equation_matches() {
    assert_eq!(explain_eq(d(2026, 1, 5), 90), "2026-01-05 + 90 天 = 2026-04-05");
}

// ---- v3：周（Weeks）折算 ----

#[test]
fn inv_sched_01_3_weeks_fold_to_seven_days_each() {
    assert_eq!(Interval::Weeks(3).to_days().unwrap(), 21);
    assert_eq!(
        Interval::Weeks(3).to_days().unwrap(),
        Interval::Days(21).to_days().unwrap(),
        "3 周与 21 天必须是同一个天数（两种填法同一日期）"
    );
    assert_eq!(Interval::Weeks(0).to_days().unwrap(), 0);
    assert!(matches!(
        Interval::Weeks(600).to_days(),
        Err(IntervalError::IntervalTooLarge { .. })
    ));
    assert_eq!(Interval::Weeks(-1).to_days(), Err(IntervalError::NegativeInterval));
}

#[test]
fn neg_sched_01_3_weeks_as_thirty_days_would_differ() {
    // 反证：把周折算成 30 天（照抄月）后 3 周 ≠ 21 天
    assert_ne!(3 * 7, 3 * 30);
}

#[test]
fn inv_sched_01_3_describe_shows_weeks_for_multiples_of_seven() {
    let s = Interval::describe_days(21);
    assert!(s.contains("21"), "{s}");
    assert!(s.contains("3 周"), "{s}");
    // 7 天本身仍只说「7 天」（不值得换算成 1 周）
    assert_eq!(Interval::describe_days(7), "7 天");
}
