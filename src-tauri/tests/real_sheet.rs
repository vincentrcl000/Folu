//! 真表格式的端到端用例：合并单元格向下填充、标题行跳过、病人号身份键、
//! 回访时间 / 回访反馈写回、门诊号 / 报告时间 / 报告结论落库。
//!
//! 真表（用户 2026-12-16 提供）的列：
//! `病人姓名 | 报告时间 | 病人号 | 门诊号 | 电话号码 | 回访时间 | 回访反馈 | 报告结论`

use folu_core::commands::DbLookup;
use folu_core::date::Date;
use folu_core::domain::import::commit::{
    commit, resolve, CommitError, Confirmations, ConflictDecision, TaskPlanner,
};
use folu_core::domain::import::reader::read_sheet;
use folu_core::domain::import::validate::{map_headers, triage, triage_with_template, Field};
use folu_core::store::migrate::migrate;
use folu_core::store::patient::{Gender, MergePolicy, NewPatient, PatientRepo};
use folu_core::store::sqlite::{Db, Value};
use folu_core::store::task::{BaseMode, NewTask, TaskRepo};
use folu_core::store::template::{TaskKind, TemplateRepo};
use folu_core::uuid::Uuid;
use rust_xlsxwriter::{Format, Workbook};
use std::path::{Path, PathBuf};

fn tmpdir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("folu_realsheet_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// 造一份**与真表同形**的 xlsx：第 1 行是跨列合并的标题，第 2 行是表头，
/// 数据在第 3-5 行；姓名 / 病人号 / 电话号码 纵向合并（A3:A4 等）。
fn write_real_sheet(dir: &Path) -> PathBuf {
    let path = dir.join("real_sheet.xlsx");
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    let merge = Format::new().set_align(rust_xlsxwriter::FormatAlign::Center);

    // 第 1 行：跨列标题（合并 A1:H1）—— 必须被跳过，不能当数据行
    ws.merge_range(0, 0, 0, 7, "2024年1月1日—2026年10月22日萎缩性胃炎C-3、C级名单（2026年无复诊记录）", &merge)
        .unwrap();

    // 第 2 行：表头（真表的 8 列）
    let headers = [
        "病人姓名", "报告时间", "病人号", "门诊号", "电话号码", "回访时间", "回访反馈", "报告结论",
    ];
    for (i, h) in headers.iter().enumerate() {
        ws.write_string(1, i as u16, *h).unwrap();
    }

    // 第 3 行：张兴荣 · 第一份报告
    ws.write_string(2, 0, "张兴荣").unwrap();
    ws.write_string(2, 1, "2024/6/6").unwrap();
    ws.write_string(2, 2, "5000588065").unwrap();
    ws.write_string(2, 3, "D1712842").unwrap();
    ws.write_string(2, 4, &phone(1)).unwrap();
    ws.write_string(2, 7, "慢性萎缩性胃炎O1 胃窦溃疡（H1期）").unwrap();

    // 第 4 行：同一病人的第二份报告（姓名 / 病人号 / 电话合并自第 3 行）
    ws.write_string(3, 1, "2025/2/13").unwrap();
    ws.write_string(3, 3, "D3046412").unwrap();
    ws.write_string(3, 7, "慢性萎缩性胃炎（O1） 胃窦溃疡 慢性浅表性胃炎伴胆汁反流").unwrap();

    // 第 5 行：另一位病人
    ws.write_string(4, 0, "张秀清").unwrap();
    ws.write_string(4, 1, "2025/2/28").unwrap();
    ws.write_string(4, 2, "5000895907").unwrap();
    ws.write_string(4, 3, "D3120172").unwrap();
    ws.write_string(4, 4, &phone(2)).unwrap();
    ws.write_string(4, 7, "胃底隆起性病变 胃角溃疡（S2期） 慢性萎缩性胃炎（C-3）伴肠化").unwrap();

    // 合并：纵向 A3:A4 / C3:C4 / E3:E4（0 基的 2..3 行）
    ws.merge_range(2, 0, 3, 0, "张兴荣", &merge).unwrap();
    ws.merge_range(2, 2, 3, 2, "5000588065", &merge).unwrap();
    ws.merge_range(2, 4, 3, 4, &phone(1), &merge).unwrap();

    wb.save(&path).unwrap();
    path
}

fn phone(n: u32) -> String {
    format!("{}{}{:04}", "138", "0013", n)
}

fn d(y: i64, m: u32, day: u32) -> Date {
    Date::from_ymd(y, m, day).unwrap()
}

fn db() -> Db {
    let db = Db::open_memory().unwrap();
    migrate(&db).unwrap();
    db
}

/// 计划器：按模板名生成节点任务（测试用的最小实现）。
struct SimplePlanner<'a> {
    db: &'a Db,
}

impl<'a> TaskPlanner for SimplePlanner<'a> {
    fn plan(&self, visit_uuid: Uuid, template_name: &str) -> Result<Vec<NewTask>, String> {
        let repo = TemplateRepo::new(self.db);
        let tpl = repo
            .find_by_name(template_name)
            .map_err(|e| format!("{e:?}"))?
            .ok_or_else(|| format!("模板「{template_name}」不存在"))?;
        let nodes = repo.nodes(tpl.uuid).map_err(|e| format!("{e:?}"))?;
        let visit_date: String = self
            .db
            .query_one(
                "SELECT visit_date FROM visit WHERE uuid = ?",
                &[Value::Text(visit_uuid.to_string())],
            )
            .map_err(|e| e.to_string())?
            .and_then(|r| r[0].as_text().map(|s| s.to_string()))
            .ok_or("就诊不存在")?;
        let base = Date::parse(&visit_date).map_err(|e| e.to_string())?;
        Ok(nodes
            .iter()
            .map(|n| NewTask {
                visit_uuid,
                template_uuid: tpl.uuid,
                template_name: tpl.name.clone(),
                node_seq: n.seq,
                offset_days: n.offset_days,
                base_date: base,
                base_mode: BaseMode::Actual,
                due_date: base.add_days(n.offset_days as i64),
                task_kind: n.task_kind.clone(),
                origin: None,
            })
            .collect())
    }
}

fn seeded() -> Db {
    let db = db();
    let tpl = TemplateRepo::new(&db).create("胃病随访", None).unwrap();
    TemplateRepo::new(&db).add_node(tpl, 1, 30, TaskKind::Symptom).unwrap();
    db
}

// ---- 1) 标题行 + 合并单元格 ----

#[test]
fn real_1_title_row_is_skipped_and_merged_cells_are_filled_down() {
    let dir = tmpdir();
    let path = write_real_sheet(&dir);
    let sheet = read_sheet(&path).unwrap();

    assert_eq!(
        sheet.headers,
        vec!["病人姓名", "报告时间", "病人号", "门诊号", "电话号码", "回访时间", "回访反馈", "报告结论"]
    );
    assert_eq!(sheet.rows.len(), 3, "标题行不是数据行；3 行报告");

    // Excel 原始行号：数据从第 3 行起
    assert_eq!(sheet.rows[0].excel_line, 3);
    assert_eq!(sheet.rows[1].excel_line, 4);
    assert_eq!(sheet.rows[2].excel_line, 5);

    // 合并单元格向下填充：第二份报告的 姓名 / 病人号 / 电话 与第一份相同
    let r4 = &sheet.rows[1];
    assert_eq!(r4.cells[0], "张兴荣", "A3:A4 合并 → 第 4 行姓名应为张兴荣");
    assert_eq!(r4.cells[2], "5000588065");
    assert_eq!(r4.cells[4], phone(1));
    // 未合并的列仍然是自己的值
    assert_eq!(r4.cells[3], "D3046412");
    assert_eq!(r4.cells[1], "2025/2/13");

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn neg_real_1_without_fill_down_second_report_loses_name() {
    // 反证：若不做向下填充，第 4 行的姓名 / 病人号 / 电话 会是空串，
    // 分拣会把它判成「姓名不能为空」。
    let dir = tmpdir();
    let path = write_real_sheet(&dir);
    let sheet = read_sheet(&path).unwrap();
    // 用一份「手工把第 4 行合并值清空」的副本模拟不填充
    let mut broken = sheet.clone();
    broken.rows[1].cells[0] = String::new();
    let map = map_headers(&broken.headers).unwrap();
    let db = seeded();
    let t = triage(&broken.rows, &map, &DbLookup { db: &db });
    assert_eq!(t.errors.len() >= 1, true, "不填充时第 4 行会因姓名为空被拒");
    std::fs::remove_dir_all(&dir).ok();
}

// ---- 2) 真表 8 列映射与导入 ----

#[test]
fn real_2_headers_map_and_triage_accepts_all_three_rows() {
    let dir = tmpdir();
    let path = write_real_sheet(&dir);
    let sheet = read_sheet(&path).unwrap();
    let map = map_headers(&sheet.headers).unwrap();

    for f in [
        Field::Name,
        Field::ReportDate,
        Field::PatientNo,
        Field::OutpatientNo,
        Field::Phone,
        Field::FollowupTime,
        Field::FollowupFeedback,
        Field::ReportConclusion,
    ] {
        assert!(map.columns.contains_key(&f), "缺映射：{f:?}");
    }

    let db = seeded();
    let t = triage(&sheet.rows, &map, &DbLookup { db: &db });
    assert_eq!(t.errors.len(), 0, "真表 3 行应全部合法：{:?}", t.errors);
    assert_eq!(t.valid.len(), 3);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn real_3_commit_stores_patient_no_outpatient_no_report_date_and_conclusion() {
    let dir = tmpdir();
    let path = write_real_sheet(&dir);
    let sheet = read_sheet(&path).unwrap();
    let map = map_headers(&sheet.headers).unwrap();
    let db = seeded();
    let t = triage(&sheet.rows, &map, &DbLookup { db: &db });
    let resolved = resolve(&t, &Confirmations::default());
    let planner = SimplePlanner { db: &db };
    let out = commit(&db, &resolved, sheet.rows.len(), &planner).unwrap();
    assert_eq!(out.receipt.written, 3);

    // 病人：2 个（张兴荣 的两份报告按病人号归为同一人）
    assert_eq!(db.count("SELECT COUNT(*) FROM patient", &[]).unwrap(), 2);
    let p = PatientRepo::new(&db).find_by_patient_no("5000588065").unwrap().unwrap();
    assert_eq!(p.name, "张兴荣");

    // 就诊：3 条，带门诊号 / 报告时间 / 报告结论
    assert_eq!(db.count("SELECT COUNT(*) FROM visit", &[]).unwrap(), 3);
    let row = db
        .query_one(
            "SELECT outpatient_no, report_date, report_conclusion FROM visit WHERE outpatient_no = 'D3046412'",
            &[],
        )
        .unwrap()
        .unwrap();
    assert_eq!(row[0].as_text(), Some("D3046412"));
    assert_eq!(row[1].as_text(), Some("2025-02-13"));
    assert!(row[2].as_text().unwrap().contains("慢性萎缩性胃炎"));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn real_4_reimport_is_idempotent_and_cross_patient_no_reuses_the_patient() {
    let dir = tmpdir();
    let path = write_real_sheet(&dir);
    let sheet = read_sheet(&path).unwrap();
    let map = map_headers(&sheet.headers).unwrap();
    let db = seeded();

    // 第一次导入
    let t1 = triage(&sheet.rows, &map, &DbLookup { db: &db });
    let r1 = resolve(&t1, &Confirmations::default());
    let planner = SimplePlanner { db: &db };
    commit(&db, &r1, sheet.rows.len(), &planner).unwrap();

    // 第二次：全部命中冲突 → 全部 Skip → 不新增
    let t2 = triage(&sheet.rows, &map, &DbLookup { db: &db });
    assert_eq!(t2.conflicts.len(), 3, "重导时 3 行都应是冲突");
    let mut c = Confirmations::default();
    for cf in &t2.conflicts {
        c.by_line.insert(cf.line, ConflictDecision::Skip);
    }
    let r2 = resolve(&t2, &c);
    let out2 = commit(&db, &r2, sheet.rows.len(), &planner).unwrap();
    assert_eq!(out2.receipt.written, 0, "重导不得新增");
    assert_eq!(db.count("SELECT COUNT(*) FROM patient", &[]).unwrap(), 2);
    assert_eq!(db.count("SELECT COUNT(*) FROM visit", &[]).unwrap(), 3);
    std::fs::remove_dir_all(&dir).ok();
}

// ---- 3) 回访时间 / 回访反馈 写回 ----

#[test]
fn real_5_followup_columns_write_record_and_close_task() {
    let dir = tmpdir();
    let path = dir.join("with_followup.xlsx");
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    let headers = [
        "病人姓名", "报告时间", "病人号", "门诊号", "电话号码", "回访时间", "回访反馈", "报告结论",
    ];
    for (i, h) in headers.iter().enumerate() {
        ws.write_string(0, i as u16, *h).unwrap();
    }
    ws.write_string(1, 0, "张兴荣").unwrap();
    ws.write_string(1, 1, "2024/6/6").unwrap();
    ws.write_string(1, 2, "5000588065").unwrap();
    ws.write_string(1, 3, "D1712842").unwrap();
    ws.write_string(1, 4, &phone(1)).unwrap();
    ws.write_string(1, 5, "2024/6/10").unwrap(); // 回访时间
    ws.write_string(1, 6, "已电话回访，诉无反酸，嘱规律用药").unwrap(); // 回访反馈
    ws.write_string(1, 7, "慢性萎缩性胃炎O1").unwrap();
    wb.save(&path).unwrap();

    let sheet = read_sheet(&path).unwrap();
    let map = map_headers(&sheet.headers).unwrap();
    let db = seeded();
    // 真表没有「回访模板名」列：用默认模板补上（导入界面那个下拉）
    let t = triage_with_template(&sheet.rows, &map, &DbLookup { db: &db }, Some("胃病随访"));
    assert_eq!(t.errors.len(), 0, "{:?}", t.errors);
    let r = resolve(&t, &Confirmations::default());
    let planner = SimplePlanner { db: &db };
    commit(&db, &r, sheet.rows.len(), &planner).unwrap();

    // record 已写入，feedback 是那条文本
    let rec = db
        .query_one("SELECT contact_date, feedback FROM record", &[])
        .unwrap()
        .unwrap();
    assert_eq!(rec[0].as_text(), Some("2024-06-10"));
    assert!(rec[1].as_text().unwrap().contains("已电话回访"));

    // 任务被置为完成
    let st: i64 = db
        .count("SELECT COUNT(*) FROM task WHERE status = 'done'", &[])
        .unwrap();
    assert_eq!(st, 1, "有回访记录的任务应已完成");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn neg_real_5_followup_time_without_feedback_is_rejected() {
    let dir = tmpdir();
    let path = dir.join("half.xlsx");
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    let headers = [
        "病人姓名", "报告时间", "病人号", "门诊号", "电话号码", "回访时间", "回访反馈", "报告结论",
    ];
    for (i, h) in headers.iter().enumerate() {
        ws.write_string(0, i as u16, *h).unwrap();
    }
    ws.write_string(1, 0, "张兴荣").unwrap();
    ws.write_string(1, 1, "2024/6/6").unwrap();
    ws.write_string(1, 2, "5000588065").unwrap();
    ws.write_string(1, 3, "D1712842").unwrap();
    ws.write_string(1, 4, &phone(1)).unwrap();
    ws.write_string(1, 5, "2024/6/10").unwrap(); // 有回访时间
    // 回访反馈为空
    ws.write_string(1, 7, "x").unwrap();
    wb.save(&path).unwrap();

    let sheet = read_sheet(&path).unwrap();
    let map = map_headers(&sheet.headers).unwrap();
    let db = seeded();
    let t = triage(&sheet.rows, &map, &DbLookup { db: &db });
    assert_eq!(t.valid.len(), 0, "半截回访不应进 valid");
    assert_eq!(t.errors.len(), 1);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn real_6_patient_upsert_prefers_patient_no_over_phone() {
    let db = db();
    let repo = PatientRepo::new(&db);
    let mk = |phone: Option<&str>| NewPatient {
        patient_no: Some("5000588065".into()),
        name: "张兴荣".into(),
        gender: Gender::Male,
        birth_date: None,
        phone: phone.map(|s| s.to_string()),
        medical_no: None,
        note: None,
    };
    let a = repo.upsert(&mk(Some(&phone(1))), MergePolicy::Skip).unwrap();
    let b = repo.upsert(&mk(Some(&phone(9))), MergePolicy::Skip).unwrap();
    assert_eq!(a.uuid(), b.uuid(), "同一病人号 → 同一病人（即使手机号不同）");
    assert_eq!(db.count("SELECT COUNT(*) FROM patient", &[]).unwrap(), 1);
}

#[test]
fn neg_real_6_without_patient_no_lookup_a_second_row_is_created() {
    let db = db();
    let repo = PatientRepo::new(&db);
    let mut p = NewPatient {
        patient_no: Some("5000588065".into()),
        name: "张兴荣".into(),
        gender: Gender::Male,
        birth_date: None,
        phone: Some(phone(1)),
        medical_no: None,
        note: None,
    };
    repo.upsert(&p, MergePolicy::Skip).unwrap();
    // 若把病人号清掉，用不同手机号 → 会新建一行（证明病人号那一步是关键）
    p.patient_no = None;
    p.phone = Some(phone(9));
    let out = repo.upsert(&p, MergePolicy::Skip).unwrap();
    assert_eq!(db.count("SELECT COUNT(*) FROM patient", &[]).unwrap(), 2);
    let _ = out;
}

#[test]
fn real_7_commit_refuses_when_followup_has_no_task() {
    // 回访有值但没有模板 → 没有任务可挂 → 显式失败而不是静默丢
    let dir = tmpdir();
    let path = dir.join("no_template.xlsx");
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    let headers = [
        "病人姓名", "报告时间", "病人号", "门诊号", "电话号码", "回访时间", "回访反馈", "报告结论",
    ];
    for (i, h) in headers.iter().enumerate() {
        ws.write_string(0, i as u16, *h).unwrap();
    }
    ws.write_string(1, 0, "张兴荣").unwrap();
    ws.write_string(1, 1, "2024/6/6").unwrap();
    ws.write_string(1, 2, "5000588065").unwrap();
    ws.write_string(1, 3, "D1712842").unwrap();
    ws.write_string(1, 5, "2024/6/10").unwrap();
    ws.write_string(1, 6, "已回访").unwrap();
    ws.write_string(1, 7, "x").unwrap();
    wb.save(&path).unwrap();

    let sheet = read_sheet(&path).unwrap();
    let map = map_headers(&sheet.headers).unwrap();
    let db = seeded();
    let t = triage(&sheet.rows, &map, &DbLookup { db: &db });
    let r = resolve(&t, &Confirmations::default());
    let planner = SimplePlanner { db: &db };
    let out = commit(&db, &r, sheet.rows.len(), &planner).unwrap();
    // 该行进回执、写明原因；不静默丢
    assert_eq!(out.receipt.written, 0, "回访无处存的行不得算写入成功");
    assert_eq!(out.receipt.lines.len(), 1);
    assert!(
        out.receipt.lines[0].reason.contains("回访"),
        "回执原因要说明是回访没有任务可挂：{}",
        out.receipt.lines[0].reason
    );
    // 该行回滚：没有半截就诊
    assert_eq!(db.count("SELECT COUNT(*) FROM visit", &[]).unwrap(), 0);
    std::fs::remove_dir_all(&dir).ok();
}
