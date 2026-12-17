/**
 * 回访时间换算 —— 组件 `VisitTimePicker.vue` 与它的 node 用例共用的一份纯函数。
 *
 * 系数与 `M-SCHEDULE` 的 `Interval::to_days` 一致：天 = 1 / 周 = 7 / 月 = 30。
 * 组件只认**日期一个真值**：「数字 + 单位」是同一日期的另一种写法，不是第二份状态。
 */

export const UNIT_DAYS = { day: 1, week: 7, month: 30 } as const;
export type VisitUnit = keyof typeof UNIT_DAYS;
export const UNIT_LABEL: Record<VisitUnit, string> = { day: "天", week: "周", month: "月" };
export const UNITS: VisitUnit[] = ["day", "week", "month"];

function pad(n: number): string {
  return String(n).padStart(2, "0");
}

function isoOf(y: number, m: number, d: number): string {
  return `${String(y).padStart(4, "0")}-${pad(m)}-${pad(d)}`;
}

export function parseIso(iso: string): { y: number; m: number; d: number } {
  const [y, m, d] = iso.split("-").map(Number);
  return { y, m, d };
}

/** 日期加 N 天（UTC 计算，避免本地时区把日期挪一天）。 */
export function addDays(iso: string, n: number): string {
  const { y, m, d } = parseIso(iso);
  const dt = new Date(Date.UTC(y, m - 1, d + n));
  return isoOf(dt.getUTCFullYear(), dt.getUTCMonth() + 1, dt.getUTCDate());
}

/** `to − from` 的天数（整数，可为负）。 */
export function diffDays(from: string, to: string): number {
  const a = parseIso(from);
  const b = parseIso(to);
  const ms = Date.UTC(b.y, b.m - 1, b.d) - Date.UTC(a.y, a.m - 1, a.d);
  return Math.round(ms / 86_400_000);
}

/**
 * 差值 → 「数字 + 单位」：能被 30 整除写「月」，能被 7 整除写「周」，否则写「天」。
 * 差 0 写 `0 天`；负数按天原样给出（调用方禁用早于基准日的日期）。
 */
export function fromDelta(delta: number): { num: number; unit: VisitUnit } {
  if (delta > 0 && delta % UNIT_DAYS.month === 0) return { num: delta / UNIT_DAYS.month, unit: "month" };
  if (delta > 0 && delta % UNIT_DAYS.week === 0) return { num: delta / UNIT_DAYS.week, unit: "week" };
  return { num: delta, unit: "day" };
}

/** 「数字 + 单位」→ 日期 = 基准日 + N × 单位。非有限数或负数返回 null。 */
export function fromOffset(base: string, num: number, unit: VisitUnit): string | null {
  if (!Number.isFinite(num) || num < 0) return null;
  return addDays(base, Math.round(num) * UNIT_DAYS[unit]);
}

export interface Cell {
  iso: string;
  inMonth: boolean;
  day: number;
}

/** 月历网格（周一开头，按周补齐整行）。 */
export function monthCells(year: number, month: number): Cell[] {
  const first = isoOf(year, month, 1);
  const { y, m, d } = parseIso(first);
  const dow = (new Date(Date.UTC(y, m - 1, d)).getUTCDay() + 6) % 7; // 周一 = 0
  const start = addDays(first, -dow);
  const daysInMonth = new Date(Date.UTC(year, month, 0)).getUTCDate();
  const total = Math.ceil((dow + daysInMonth) / 7) * 7;
  return Array.from({ length: total }, (_, i) => {
    const iso = addDays(start, i);
    const p = parseIso(iso);
    return { iso, inMonth: p.y === year && p.m === month, day: p.d };
  });
}
