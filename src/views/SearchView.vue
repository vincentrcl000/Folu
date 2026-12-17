<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import { save } from "@tauri-apps/plugin-dialog";
import { api, parseError, todayIso, type SearchRow } from "../api";
import PatientTimeline from "./PatientTimeline.vue";
import Modal from "../components/Modal.vue";
import VisitTimePicker from "../components/VisitTimePicker.vue";

const form = ref({ name: "", phone: "", diagnosis: "", status: "" });
const rows = ref<SearchRow[]>([]);
const total = ref(0);
/** 1 基页码。 */
const page = ref(1);
const pageSize = ref(20);
/** 病历弹窗的患者 uuid；null = 关闭（FR-012：患者信息 + 病历，独立弹窗）。 */
const selected = ref<string | null>(null);
const busy = ref(false);
const error = ref("");
const notice = ref("");
/** 「录入回访时间」弹窗针对的患者行；null = 关闭。 */
const pickerRow = ref<SearchRow | null>(null);
const pickerBusy = ref(false);
const pickerError = ref("");

function openPicker(r: SearchRow) {
  pickerError.value = "";
  pickerRow.value = r;
}

function closePicker() {
  if (pickerBusy.value) return;
  pickerRow.value = null;
  pickerError.value = "";
}

/** 保存 = 把该患者最早一条待办任务改期到所选日期（commands::set_next_visit）。 */
async function saveNextVisit(date: string) {
  const row = pickerRow.value;
  if (!row) return;
  pickerBusy.value = true;
  pickerError.value = "";
  try {
    const out = await api.setNextVisit(row.patient_uuid, date);
    pickerRow.value = null;
    notice.value = `已把 ${row.name} 的下次回访时间设为 ${out.due_date}（原 ${out.original_due}）—— ${out.explain}`;
    error.value = "";
    await load();
  } catch (e) {
    pickerError.value = parseError(e).message;
  } finally {
    pickerBusy.value = false;
  }
}


/** 页头 + 筛选表单 + 表头 + 页脚 + 页边距的固定占用（px）。行高取 41px（与 .ledger td 实测一致）。 */
const CHROME_HEIGHT = 430;
const ROW_HEIGHT = 41;

/** 按窗口高度算每页条数：屏幕高则多、矮则少（FR-013）。 */
function computePageSize(): number {
  const usable = window.innerHeight - CHROME_HEIGHT;
  const n = Math.floor(usable / ROW_HEIGHT);
  return Math.min(100, Math.max(5, n));
}

const pageCount = computed(() => Math.max(1, Math.ceil(total.value / pageSize.value)));

/** 页码序列：1 … 当前±2 … N，避免几十个页码挤满页脚。 */
const pageItems = computed<(number | "…")[]>(() => {
  const n = pageCount.value;
  const cur = page.value;
  if (n <= 7) return Array.from({ length: n }, (_, i) => i + 1);
  const out: (number | "…")[] = [1];
  const from = Math.max(2, cur - 2);
  const to = Math.min(n - 1, cur + 2);
  if (from > 2) out.push("…");
  for (let p = from; p <= to; p++) out.push(p);
  if (to < n - 1) out.push("…");
  out.push(n);
  return out;
});

async function load() {
  busy.value = true;
  error.value = "";
  try {
    const res = await api.search({
      name: form.value.name || undefined,
      phone: form.value.phone || undefined,
      diagnosis: form.value.diagnosis || undefined,
      status: form.value.status || undefined,
      offset: (page.value - 1) * pageSize.value,
      limit: pageSize.value,
    });
    rows.value = res.rows;
    total.value = res.total;
    // 总页数变少（筛选/窗口变化）时夹回范围内
    const last = Math.max(1, Math.ceil(res.total / pageSize.value));
    if (page.value > last) {
      page.value = last;
      await load();
    }
  } catch (e) {
    error.value = parseError(e).message;
  } finally {
    busy.value = false;
  }
}

/** 条件变了就回第 1 页再查 —— 否则筛选后停在「第 5 页」会看到空表。 */
function run() {
  page.value = 1;
  void load();
}

function reset() {
  form.value = { name: "", phone: "", diagnosis: "", status: "" };
  selected.value = null;
  run();
}

function goto(p: number) {
  const last = pageCount.value;
  const target = Math.min(last, Math.max(1, p));
  if (target === page.value) return;
  page.value = target;
  selected.value = null;
  void load();
}

let resizeTimer: number | undefined;
function onResize() {
  window.clearTimeout(resizeTimer);
  resizeTimer = window.setTimeout(() => {
    const next = computePageSize();
    if (next !== pageSize.value) {
      pageSize.value = next;
      void load();
    }
  }, 120);
}

onMounted(() => {
  pageSize.value = computePageSize();
  window.addEventListener("resize", onResize);
  void load();
});

onUnmounted(() => {
  window.removeEventListener("resize", onResize);
  window.clearTimeout(resizeTimer);
});

watch(total, () => {
  if (page.value > pageCount.value) page.value = pageCount.value;
});

async function exportRows(pending: boolean, format: "xlsx" | "csv") {
  error.value = "";
  notice.value = "";
  try {
    const out = await save({
      defaultPath: pending ? "待访清单.xlsx" : "回访结果.xlsx",
      filters: [{ name: format.toUpperCase(), extensions: [format] }],
    });
    if (!out) return;
    const n = await api.exportTo(out, pending, format);
    notice.value = `已导出 ${n} 行 → ${out}`;
  } catch (e) {
    error.value = parseError(e).message;
  }
}
</script>

<template>
  <div>
    <header class="page-head">
      <div>
        <h1 class="page-title">检索患者</h1>
        <p class="page-note">
          打开即列出全部患者；所有筛选条件都是「并且」：加一个条件，结果只会变少不会变多 ——
          这样你才敢用筛选。每页条数随窗口高度自适应。
        </p>
      </div>
      <div class="btn-row">
        <button class="btn" @click="exportRows(false, 'xlsx')">导出回访结果 xlsx</button>
        <button class="btn" @click="exportRows(true, 'xlsx')">导出待访清单 xlsx</button>
      </div>
    </header>

    <div v-if="error" class="notice notice--alarm">{{ error }}</div>
    <div v-if="notice" class="notice notice--ok">{{ notice }}</div>

    <div class="sheet reveal" style="padding: 16px 18px; margin-bottom: 24px">
      <div class="form-grid" style="margin-bottom: 14px">
        <label class="field">
          <span class="field-label">姓名</span>
          <input v-model="form.name" class="input" placeholder="支持片段" @keyup.enter="run" />
        </label>
        <label class="field">
          <span class="field-label">手机号</span>
          <input v-model="form.phone" class="input num" placeholder="开头匹配" @keyup.enter="run" />
        </label>
        <label class="field">
          <span class="field-label">诊断</span>
          <input v-model="form.diagnosis" class="input" placeholder="支持片段" @keyup.enter="run" />
        </label>
        <label class="field">
          <span class="field-label">任务状态</span>
          <select v-model="form.status" class="select">
            <option value="">全部</option>
            <option value="pending">待办</option>
            <option value="done">已完成</option>
            <option value="skipped">已跳过</option>
            <option value="cancelled">已取消</option>
          </select>
        </label>
      </div>
      <div class="btn-row">
        <button class="btn btn--primary" :disabled="busy" @click="run">
          {{ busy ? "查询中…" : "检索" }}
        </button>
        <button class="btn" @click="reset">清空条件</button>
        <span class="page-note" style="margin: 0 0 0 8px">
          不输条件直接点「检索」也是全部患者。
        </span>
      </div>
    </div>

    <section class="section reveal">
      <div class="section-head">
        <h2 class="section-title">患者名单</h2>
        <span class="section-count">{{ total }} 人</span>
        <div class="section-rule" />
      </div>

      <div v-if="rows.length" class="sheet" style="overflow: hidden">
        <table class="ledger ledger--fixed">
          <thead>
            <tr>
              <th style="width: 92px">姓名</th>
              <th style="width: 104px">病人号</th>
              <th style="width: 92px">门诊号</th>
              <th style="width: 100px">报告时间</th>
              <th>报告结论</th>
              <th style="width: 196px"></th>
            </tr>
          </thead>
          <tbody>
            <tr
              v-for="r in rows"
              :key="r.patient_uuid"
              style="cursor: pointer"
              @click="selected = r.patient_uuid"
            >
              <td class="cell-name">{{ r.name }}</td>
              <td class="num cell-muted">{{ r.patient_no ?? "—" }}</td>
              <td class="num cell-muted">{{ r.outpatient_no ?? "—" }}</td>
              <td class="num cell-muted">{{ r.report_date ?? "—" }}</td>
              <td class="cell-muted" :title="r.report_conclusion ?? ''">
                <span class="ellipsis">{{ r.report_conclusion ?? "—" }}</span>
              </td>
              <td>
                <div class="btn-row" style="gap: 6px; justify-content: flex-end">
                  <button class="btn btn--ghost" type="button" @click.stop="openPicker(r)">
                    录入回访时间
                  </button>
                  <span class="btn btn--ghost">病历 →</span>
                </div>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
      <div v-else class="sheet">
        <div class="empty">
          <span class="empty-mark">{{ total === 0 && !form.name && !form.phone && !form.diagnosis && !form.status ? "还没有患者" : "没有匹配的患者" }}</span>
          {{ total === 0 && !form.name && !form.phone && !form.diagnosis && !form.status
            ? "先到「导入名单」把 Excel 导进来。"
            : "试试放宽条件，或者检查手机号是不是只输了后几位。" }}
        </div>
      </div>

      <!-- 右下角分页：共 X 人 · 上一页 · 页码 · 下一页 -->
      <div class="pager">
        <span class="pager-total">共 <b class="num">{{ total }}</b> 人</span>
        <button
          class="btn btn--ghost pager-btn"
          :disabled="page <= 1 || busy"
          @click="goto(page - 1)"
        >
          上一页
        </button>
        <template v-for="(it, i) in pageItems" :key="`${it}-${i}`">
          <span v-if="it === '…'" class="pager-gap">…</span>
          <button
            v-else
            class="btn pager-btn pager-num"
            :class="{ 'pager-num--current': it === page }"
            :disabled="busy"
            :aria-current="it === page ? 'page' : undefined"
            @click="goto(it as number)"
          >
            {{ it }}
          </button>
        </template>
        <button
          class="btn btn--ghost pager-btn"
          :disabled="page >= pageCount || busy"
          @click="goto(page + 1)"
        >
          下一页
        </button>
      </div>
    </section>

    <!-- 病历：独立弹窗（患者信息 + 病历；与待回访列表同一个弹窗组件） -->
    <Modal :open="selected !== null" title="病历" wide @close="selected = null">
      <PatientTimeline v-if="selected" :patient-uuid="selected" heading="病历" />
    </Modal>
    <!-- 录入回访时间：共享组件（基准日 = 今天；保存 = 改期最早一条待办任务） -->
    <VisitTimePicker
      :open="pickerRow !== null"
      :title="`录入回访时间${pickerRow ? ' · ' + pickerRow.name : ''}`"
      :base-date="todayIso()"
      :model-value="pickerRow?.next_due_date ?? null"
      :busy="pickerBusy"
      :error="pickerError"
      @close="closePicker"
      @confirm="saveNextVisit"
    />

  </div>
</template>
