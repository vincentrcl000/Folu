/**
 * `SLICE-FOLLOW-07` 的 INV-SLICE-FOLLOW-07-5 / NEG-SLICE-FOLLOW-07-5：
 * 组件两种输入（日历点选 / 数字 + 单位）必须得出同一日期。
 *
 * 跑法：`node --test tests/visitTime.test.ts`（Node ≥ 23 直接剥类型，无需构建）。
 */
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  addDays,
  diffDays,
  fromDelta,
  fromOffset,
  monthCells,
  UNIT_DAYS,
} from "../src/lib/visitTime.ts";

const BASE = "2026-12-17";

test("inv_07_5_three_weeks_equals_21_days", () => {
  assert.equal(fromOffset(BASE, 3, "week"), addDays(BASE, 21));
  assert.equal(fromOffset(BASE, 21, "day"), addDays(BASE, 21));
  assert.equal(fromOffset(BASE, 3, "week"), "2027-01-07");
});

test("inv_07_5_three_months_equals_90_days", () => {
  assert.equal(fromOffset(BASE, 3, "month"), addDays(BASE, 90));
  assert.equal(fromOffset(BASE, 90, "day"), addDays(BASE, 90));
  assert.equal(UNIT_DAYS.month, 30);
});

test("inv_07_5_calendar_pick_backfills_same_offset", () => {
  // 点日历 2027-01-07 → 回填「3 周」；再用回填值重算回同一日
  const picked = "2027-01-07";
  const { num, unit } = fromDelta(diffDays(BASE, picked));
  assert.deepEqual({ num, unit }, { num: 3, unit: "week" });
  assert.equal(fromOffset(BASE, num, unit), picked);
});

test("inv_07_5_backfill_prefers_month_then_week_then_day", () => {
  assert.deepEqual(fromDelta(90), { num: 3, unit: "month" });
  assert.deepEqual(fromDelta(21), { num: 3, unit: "week" });
  assert.deepEqual(fromDelta(10), { num: 10, unit: "day" });
  assert.deepEqual(fromDelta(0), { num: 0, unit: "day" });
});

test("neg_07_5_month_as_31_days_would_diverge", () => {
  // 反证：把月折算改成 31 天后，「3 月」与「90 天」不再相等。
  const wrongMonth = fromOffset(BASE, 3, "month");
  assert.notEqual(wrongMonth, addDays(BASE, 3 * 31), "按 30 天折算时 3 月 ≠ 93 天");
  assert.notEqual(fromOffset(BASE, 3, "month"), addDays(BASE, 3 * 31));
});

test("neg_07_5_negative_offset_is_refused", () => {
  assert.equal(fromOffset(BASE, -1, "day"), null);
  assert.equal(fromOffset(BASE, Number.NaN, "day"), null);
});

test("month_grid_covers_whole_month_monday_first", () => {
  const cells = monthCells(2026, 12);
  assert.equal(cells.length % 7, 0);
  assert.ok(cells.some((c) => c.iso === "2026-12-01" && c.inMonth));
  assert.ok(cells.some((c) => c.iso === "2026-12-31" && c.inMonth));
  // 周一开头：第一格是周一
  assert.equal(new Date(cells[0].iso + "T00:00:00Z").getUTCDay(), 1);
  // 跨年：12 月网格里出现次年 1 月的补齐格
  assert.ok(cells.some((c) => !c.inMonth && c.iso.startsWith("2027-01")));
});
