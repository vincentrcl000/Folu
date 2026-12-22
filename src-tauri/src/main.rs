//! 桌面外壳：把 `commands` 的用例暴露成 IPC。
//!
//! 这一层只做三件事：拿状态、调用例、把错误序列化。
//! **没有任何业务判断** —— 判断全在 `folu_core::commands`，与 CLI 共用同一份实现，
//! 所以「CLI 验过的行为」和「界面走的行为」不可能分叉。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use folu_core::commands as uc;
use folu_core::date::Date;
use folu_core::domain::query::Filter;
use folu_core::store::migrate::migrate;
use folu_core::store::sqlite::Db;
use std::path::PathBuf;

/// 应用状态：**只存库文件路径**，不存连接。
///
/// 两个理由，都是硬约束：
/// 1. `Db` 内含 `*mut RawDb`，不满足 `Send`，放进 Tauri 的 state 根本编译不过；
/// 2. 即使能放，一个长命连接被 IPC 并发调用共享会串行化所有请求。
/// 每命令开一个连接、用完即关，配 WAL 反而更稳。
pub struct AppState {
    db_path: PathBuf,
}

impl AppState {
    fn open(&self) -> Result<Db, String> {
        let db = Db::open(&self.db_path.to_string_lossy())
            .map_err(|e| format!("打开数据库失败：{e}"))?;
        migrate(&db).map_err(|e| format!("数据库迁移失败：{e}"))?;
        Ok(db)
    }
}

fn today() -> Date {
    uc::today()
}

fn serr(e: uc::UseCaseError) -> String {
    serde_json::to_string(&e).unwrap_or_else(|_| format!("{e}"))
}

// ---------- 清单 ----------

#[tauri::command]
fn list_tasks(state: tauri::State<'_, AppState>, horizon_days: Option<u32>) -> Result<uc::TaskListDto, String> {
    let db = state.open()?;
    uc::task_list(&db, today(), horizon_days.unwrap_or(7)).map_err(serr)
}

#[tauri::command]
fn get_counts(state: tauri::State<'_, AppState>) -> Result<uc::CountsDto, String> {
    let db = state.open()?;
    uc::counts(&db).map_err(serr)
}

#[tauri::command]
fn get_templates(state: tauri::State<'_, AppState>) -> Result<Vec<(String, String)>, String> {
    let db = state.open()?;
    uc::templates(&db).map_err(serr)
}

// ---------- 登记 ----------

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterPayload {
    pub task_uuid: String,
    pub contact_date: String,
    pub status: String,
    pub channel: String,
    pub symptom: Option<String>,
    pub adherence: Option<String>,
    pub need_revisit: Option<bool>,
    pub feedback: Option<String>,
    /// 是否查 Hp（NULL / true 是 / false 否）
    pub hp_tested: Option<bool>,
    /// Hp 结果："positive" 阳性 / "negative" 阴性
    pub hp_result: Option<String>,
    /// 是否病检（NULL / true 是 / false 否）
    pub biopsy_done: Option<bool>,
    /// 病检结果自由文本
    pub biopsy_result: Option<String>,
    /// 下次回访时间（YYYY-MM-DD）。界面两种填法（日历 / 数字+单位）都归一到这个日期。
    pub next_visit: Option<String>,
    pub end_after_visit: bool,
    pub base_mode: String,
}

#[tauri::command]
fn register(payload: RegisterPayload, state: tauri::State<'_, AppState>) -> Result<uc::SaveResultDto, String> {
    let db = state.open()?;
    let input = uc::RegisterInput {
        task_uuid: payload.task_uuid,
        contact_date: payload.contact_date,
        status: payload.status,
        channel: payload.channel,
        symptom: payload.symptom,
        adherence: payload.adherence,
        need_revisit: payload.need_revisit,
        feedback: payload.feedback,
        hp_tested: payload.hp_tested,
        hp_result: payload.hp_result,
        biopsy_done: payload.biopsy_done,
        biopsy_result: payload.biopsy_result,
        next_visit: payload.next_visit,
        end_after_visit: payload.end_after_visit,
        base_mode: payload.base_mode,
    };
    uc::register_followup(&db, &input, today()).map_err(serr)
}

// ---------- 导入 ----------

/// 读表：xlsx 走 calamine，csv 走简单解析，都产出 `(headers, rows)`。
fn read_table(path: &str) -> Result<(Vec<String>, Vec<folu_core::domain::import::validate::RawRow>), String> {
    let lower = path.to_lowercase();
    if lower.ends_with(".xlsx") || lower.ends_with(".xls") || lower.ends_with(".xlsm") {
        let sheet = folu_core::domain::import::read_sheet(std::path::Path::new(path))
            .map_err(|e| e.to_string())?;
        return Ok((sheet.headers, sheet.rows));
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let text = text.trim_start_matches('\u{feff}');
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let header_line = lines.next().ok_or("文件为空")?;
    let headers = split_csv(header_line);
    let rows = lines
        .enumerate()
        .map(|(i, l)| folu_core::domain::import::validate::RawRow {
            excel_line: i + 2,
            cells: split_csv(l),
        })
        .collect();
    Ok((headers, rows))
}

fn split_csv(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cell = String::new();
    let mut in_q = false;
    let mut it = line.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' if in_q => {
                if it.peek() == Some(&'"') {
                    cell.push('"');
                    it.next();
                } else {
                    in_q = false;
                }
            }
            '"' => in_q = true,
            ',' if !in_q => out.push(std::mem::take(&mut cell)),
            other => cell.push(other),
        }
    }
    out.push(cell);
    out
}

#[tauri::command]
fn import_preview(
    path: String,
    template: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<uc::ImportPreviewDto, String> {
    let db = state.open()?;
    let (headers, rows) = read_table(&path)?;
    uc::import_preview(&db, &headers, &rows, template.as_deref()).map_err(serr)
}

#[tauri::command]
fn import_commit(
    path: String,
    policy: String,
    template: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<uc::ImportResultDto, String> {
    let db = state.open()?;
    let (headers, rows) = read_table(&path)?;
    let p = match policy.as_str() {
        "skip" => uc::ConflictPolicy::Skip,
        "overwrite" => uc::ConflictPolicy::Overwrite,
        "create-new" => uc::ConflictPolicy::CreateNew,
        _ => uc::ConflictPolicy::Undecided,
    };
    uc::import_commit(&db, &headers, &rows, p, template.as_deref()).map_err(serr)
}

// ---------- 报表 ----------

#[tauri::command]
fn month_summary(month: String, state: tauri::State<'_, AppState>) -> Result<uc::MonthStatsDto, String> {
    let db = state.open()?;
    let any = Date::parse(&month).map_err(|_| format!("月份不是合法日期：{month}"))?;
    uc::month_stats_dto(&db, any, today()).map_err(serr)
}

#[tauri::command]
fn search(
    name: Option<String>,
    phone: Option<String>,
    diagnosis: Option<String>,
    status: Option<String>,
    offset: Option<usize>,
    limit: Option<usize>,
    state: tauri::State<'_, AppState>,
) -> Result<uc::SearchPageDto, String> {
    let db = state.open()?;
    let filter = Filter {
        name_like: name,
        phone_like: phone,
        diagnosis_like: diagnosis,
        status,
        ..Default::default()
    };
    uc::search_page(&db, &filter, offset.unwrap_or(0), limit.unwrap_or(50)).map_err(serr)
}

#[tauri::command]
fn export_to(out: String, pending: bool, format: String, state: tauri::State<'_, AppState>) -> Result<usize, String> {
    let db = state.open()?;
    let f = match format.as_str() {
        "xlsx" => folu_core::domain::export::Format::Xlsx,
        _ => folu_core::domain::export::Format::Csv,
    };
    uc::export(&db, std::path::Path::new(&out), pending, f, today()).map_err(serr)
}

// ---------- 保全 ----------

#[tauri::command]
fn create_backup(out: String, passphrase: String, state: tauri::State<'_, AppState>) -> Result<uc::BackupInfoDto, String> {
    let db = state.open()?;
    uc::backup(&db, &state.db_path, std::path::Path::new(&out), &passphrase).map_err(serr)
}

#[tauri::command]
fn restore_backup(from: String, passphrase: String, state: tauri::State<'_, AppState>) -> Result<i32, String> {
    // 还原会覆盖库文件，因此这里**不开连接**：任何持有的句柄都会让 rename 失败或读到旧页。
    uc::restore(&state.db_path, std::path::Path::new(&from), &passphrase).map_err(serr)
}

#[tauri::command]
fn clear_data(confirmed: bool, state: tauri::State<'_, AppState>) -> Result<(), String> {
    let db = state.open()?;
    uc::clear_all(&db, confirmed).map_err(serr)
}

#[tauri::command]
fn data_location() -> Result<String, String> {
    folu_core::store::backup::data_dir()
        .map(|p| p.display().to_string())
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn patient_timeline(
    patient_uuid: String,
    state: tauri::State<'_, AppState>,
) -> Result<uc::TimelineDto, String> {
    let db = state.open()?;
    uc::patient_timeline(&db, &patient_uuid).map_err(serr)
}
// ---------- 平台录入回访时间（SLICE-FOLLOW-07） ----------

/// 把该患者最早一条待办任务改期到所选日期（检索页「录入回访时间」）。
#[tauri::command]
fn set_next_visit(
    patient_uuid: String,
    next_visit: String,
    state: tauri::State<'_, AppState>,
) -> Result<uc::SetNextVisitDto, String> {
    let db = state.open()?;
    let input = uc::SetNextVisitInput { patient_uuid, next_visit };
    uc::set_next_visit(&db, &input, today()).map_err(serr)
}


// ---------- 启动 ----------

fn open_db_path() -> PathBuf {
    let dir = folu_core::store::backup::data_dir()
        .unwrap_or_else(|_| std::env::temp_dir().join("Folu"));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("folu.sqlite3");
    // 启动时先建库并迁移一次：让「首次启动」失败立刻暴露，而不是等用户点第一个按钮。
    {
        let db = Db::open(&path.to_string_lossy()).expect("无法打开数据库");
        migrate(&db).expect("数据库迁移失败");
    }
    path
}

fn main() {
    let db_path = open_db_path();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState { db_path })
        .invoke_handler(tauri::generate_handler![
            list_tasks,
            get_counts,
            get_templates,
            register,
            import_preview,
            import_commit,
            month_summary,
            search,
            export_to,
            create_backup,
            restore_backup,
            clear_data,
            data_location,
            patient_timeline,            set_next_visit,

        ])
        .run(tauri::generate_context!())
        .expect("启动 Tauri 应用失败");
}
