/**
 * 与 Rust 侧的 IPC 契约。
 *
 * 类型逐一对应 `src-tauri/src/commands.rs` 的 DTO。改契约必须两边同时改 ——
 * 这也是为什么这里不用 `any`：字段名写错时 `vue-tsc` 会拦下来。
 */
import { invoke } from "@tauri-apps/api/core";

export interface TaskCard {
  uuid: string;
  patient_uuid: string;
  patient_name: string;
  phone: string | null;
  visit_date: string;
  due_date: string;
  days_overdue: number;
  template_name: string;
  node_seq: number;
  task_kind: "symptom" | "recheck" | "revisit";
  status: string;
  // ---- 真表的四列（v2）----
  patient_no: string | null;
  outpatient_no: string | null;
  report_date: string | null;
  report_conclusion: string | null;
}

export interface TaskList {
  today: TaskCard[];
  overdue: TaskCard[];
  upcoming: TaskCard[];
  /** 回访队列：全部 pending 按 due_date 升序（含 7 天以外的未来任务）。 */
  queue: TaskCard[];
  disjoint: boolean;
}

export interface RowError {
  line: number;
  column: string | null;
  raw_value: string;
  reason: string;
}

export interface ImportPreview {
  total: number;
  valid: number;
  errors: number;
  conflicts: number;
  pending: number;
  error_lines: RowError[];
  conflict_lines: number[];
}

export interface ImportResult {
  total: number;
  written: number;
  errors: number;
  conflicts: number;
  pending: number;
  receipt_csv: string;
}

export interface MonthStats {
  due: number;
  visited: number;
  not_visited: number;
  lost: number;
  connect_rate: number;
  by_connect: [string, number][];
  by_template: [string, number][];
  caliber: string;
}

export interface Counts {
  patient: number;
  visit: number;
  template: number;
  template_node: number;
  task: number;
  record: number;
  task_reschedule: number;
  local_reminder_state: number;
}

export interface SaveResult {
  record_uuid: string;
  next_due: string | null;
  branch: "next" | "redial" | "end";
  explain: string;
}

export interface BackupInfo {
  path: string;
  schema_version: number;
  created_at: string;
}

export interface TimelineEntry {
  at: string;
  kind: "visit" | "task" | "record";
  visit_uuid: string;
  chain_label: string;
  summary: string;
  task_uuid: string | null;
  status: string | null;
  voided: boolean;
}

/** 患者信息模块（FR-012）：真表那一行的五列。 */
export interface PatientInfo {
  patient_no: string | null;
  outpatient_no: string | null;
  phone: string | null;
  report_date: string | null;
  report_conclusion: string | null;
}

export interface Timeline {
  patient_uuid: string;
  patient_name: string;
  /** 患者信息（最近一次就诊的那份报告）。 */
  patient_info: PatientInfo;
  entries: TimelineEntry[];
  chains: number;
}

/** 患者名单的一行（FR-013）：姓名 + 真表的四列（病人号 / 门诊号 / 报告时间 / 报告结论）。
 *  **不含手机号** —— 手机号只作筛选条件，不显示。 */
export interface SearchRow {
  patient_uuid: string;
  name: string;
  patient_no: string | null;
  outpatient_no: string | null;
  report_date: string | null;
  report_conclusion: string | null;  /** 该患者最早一条待办任务的到期日（无待办 → null）；「录入回访时间」弹窗回显当前值。 */
  next_due_date: string | null;

}

/** 检索的一页：rows 是当前页，total 是全量计数（FR-013 服务端分页）。 */
export interface SearchPage {
  rows: SearchRow[];
  total: number;
}

export interface RegisterPayload {
  taskUuid: string;
  contactDate: string;
  status: "connected" | "unreachable" | "wrong_number" | "refused";
  channel: "phone" | "sms" | "wechat" | "visit";
  symptom: string | null;
  adherence: string | null;
  needRevisit: boolean | null;
  /** 回访反馈（主字段，自由文本）—— 接通时必填 */
  feedback: string | null;
  /** 是否查 Hp：null 未填 / true 是 / false 否 */
  hpTested: boolean | null;
  /** Hp 结果：仅 hpTested=true 时非空 */
  hpResult: "positive" | "negative" | null;
  /** 是否病检：null 未填 / true 是 / false 否 */
  biopsyDone: boolean | null;
  /** 病检结果自由文本：仅 biopsyDone=true 时非空 */
  biopsyResult: string | null;
  /** 下次回访时间（YYYY-MM-DD）：日历选的，或 数字+单位 算出的，归一到这个日期 */
  nextVisit: string | null;
  endAfterVisit: boolean;
  baseMode: "plan" | "actual";
}
/** 平台录入回访时间（SLICE-FOLLOW-07）：改期该患者最早一条待办任务。 */
export interface SetNextVisitResult {
  task_uuid: string;
  original_due: string;
  due_date: string;
  explain: string;
}


export const api = {
  listTasks: (horizonDays = 7) =>
    invoke<TaskList>("list_tasks", { horizonDays }),

  counts: () => invoke<Counts>("get_counts"),

  templates: () => invoke<[string, string][]>("get_templates"),

  register: (payload: RegisterPayload) => invoke<SaveResult>("register", { payload }),
  setNextVisit: (patientUuid: string, nextVisit: string) =>
    invoke<SetNextVisitResult>("set_next_visit", { patientUuid, nextVisit }),


  importPreview: (path: string, template: string | null) =>
    invoke<ImportPreview>("import_preview", { path, template }),

  importCommit: (path: string, policy: string, template: string | null) =>
    invoke<ImportResult>("import_commit", { path, policy, template }),

  monthSummary: (month: string) => invoke<MonthStats>("month_summary", { month }),

  search: (q: {
    name?: string;
    phone?: string;
    diagnosis?: string;
    status?: string;
    offset: number;
    limit: number;
  }) => invoke<SearchPage>("search", q),

  exportTo: (out: string, pending: boolean, format: "xlsx" | "csv") =>
    invoke<number>("export_to", { out, pending, format }),

  createBackup: (out: string, passphrase: string) =>
    invoke<BackupInfo>("create_backup", { out, passphrase }),

  restoreBackup: (from: string, passphrase: string) =>
    invoke<number>("restore_backup", { from, passphrase }),

  clearData: (confirmed: boolean) => invoke<void>("clear_data", { confirmed }),

  dataLocation: () => invoke<string>("data_location"),

  timeline: (patientUuid: string) =>
    invoke<Timeline>("patient_timeline", { patientUuid }),
};

/** Tauri 的错误是 `[code] 说明` 形式；把它拆成可读的两段。 */
export function parseError(e: unknown): { code: string; message: string } {
  const raw = typeof e === "string" ? e : e instanceof Error ? e.message : String(e);
  const m = raw.match(/^\[([^\]]+)\]\s*(.*)$/s);
  return m ? { code: m[1], message: m[2] } : { code: "", message: raw };
}

/** 本地日期 YYYY-MM-DD（不用 toISOString：那会按 UTC 截断，跨零点会错一天）。 */
export function todayIso(): string {
  const d = new Date();
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
}

export function monthIso(): string {
  const d = new Date();
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-15`;
}
