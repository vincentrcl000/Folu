<script setup lang="ts">
/**
 * 回访时间填写组件（SLICE-FOLLOW-07）—— 检索页「录入回访时间」与回访录入页「下次回访时间」共用。
 *
 * 一个弹窗里同时给出**月历**与**数字 + 单位（天 / 周 / 月）**两种写法，双向同步：
 * 点日历某天 → 数字+单位回填为「基准日 → 所选日」的差值；填数字+单位 → 日历跳到那一天。
 * 对外只发 `confirm(date)` —— 日期是唯一真值，组件不写库、不发请求。
 */
import { computed, ref, watch } from "vue";
import Modal from "./Modal.vue";
import {
  fromDelta,
  fromOffset,
  diffDays,
  monthCells,
  parseIso,
  UNIT_LABEL,
  UNITS,
  type VisitUnit,
} from "../lib/visitTime";

const props = defineProps<{
  open: boolean;
  title: string;
  /** 基准日（YYYY-MM-DD）：数字+单位 的起点；早于它的日期不可选。 */
  baseDate: string;
  /** 当前值（YYYY-MM-DD）；null = 未设置。 */
  modelValue: string | null;
  busy?: boolean;
  error?: string;
}>();

const emit = defineEmits<{ close: []; confirm: [date: string] }>();

const WEEK = ["一", "二", "三", "四", "五", "六", "日"];

const selected = ref<string | null>(null);
const num = ref<number | string>(0);
const unit = ref<VisitUnit>("day");
const viewYear = ref(2026);
const viewMonth = ref(1);

function setView(iso: string) {
  const p = parseIso(iso);
  viewYear.value = p.y;
  viewMonth.value = p.m;
}

/** 打开时从当前值（不可早于基准日）初始化；没有值就落在基准日那一月、0 天。 */
function init() {
  const start = props.modelValue && props.modelValue >= props.baseDate ? props.modelValue : null;
  if (start) {
    selected.value = start;
    setView(start);
    const d = fromDelta(diffDays(props.baseDate, start));
    num.value = d.num;
    unit.value = d.unit;
  } else {
    selected.value = null;
    setView(props.baseDate);
    num.value = 0;
    unit.value = "day";
  }
}

watch(
  () => props.open,
  (open) => {
    if (open) init();
  },
);
watch(
  () => props.baseDate,
  () => {
    if (props.open) init();
  },
);

const cells = computed(() => monthCells(viewYear.value, viewMonth.value));

/** 填数字 / 换单位 → 日期 = 基准日 + N × 单位，日历跟着定位。 */
function applyOffset() {
  const raw = typeof num.value === "string" ? num.value.trim() : num.value;
  const n = Number(raw);
  if (raw === "" || !Number.isFinite(n) || n < 0) {
    selected.value = null;
    return;
  }
  const iso = fromOffset(props.baseDate, n, unit.value);
  if (!iso) {
    selected.value = null;
    return;
  }
  selected.value = iso;
  setView(iso);
}

/** 点日历某天 → 数字+单位回填为该差值。 */
function pick(iso: string) {
  if (iso < props.baseDate) return;
  selected.value = iso;
  const d = fromDelta(diffDays(props.baseDate, iso));
  num.value = d.num;
  unit.value = d.unit;
}

const offsetDate = computed(() => {
  const n = Number(num.value);
  if (typeof num.value === "string" && num.value.trim() === "") return null;
  return fromOffset(props.baseDate, n, unit.value);
});

const canConfirm = computed(
  () => !props.busy && selected.value !== null && selected.value >= props.baseDate,
);

function shiftMonth(delta: number) {
  let m = viewMonth.value + delta;
  let y = viewYear.value;
  if (m < 1) {
    m = 12;
    y -= 1;
  } else if (m > 12) {
    m = 1;
    y += 1;
  }
  viewYear.value = y;
  viewMonth.value = m;
}

function confirm() {
  if (canConfirm.value && selected.value) emit("confirm", selected.value);
}
</script>

<template>
  <Modal :open="open" :title="title" @close="emit('close')">
    <div class="visit-picker">
      <p class="page-note" style="margin-bottom: 12px">
        基准日 <b class="num">{{ baseDate }}</b>。点日历或填「数字 + 单位」任选其一，另一种写法自动跟着变；
        早于基准日的日期不可选。
      </p>

      <div class="visit-picker-grid">
        <!-- 月历 -->
        <div class="visit-cal">
          <div class="visit-cal-head">
            <button class="btn btn--ghost" type="button" @click="shiftMonth(-1)">‹ 上月</button>
            <span class="num visit-cal-title">{{ viewYear }} 年 {{ viewMonth }} 月</span>
            <button class="btn btn--ghost" type="button" @click="shiftMonth(1)">下月 ›</button>
          </div>
          <div class="visit-cal-week">
            <span v-for="w in WEEK" :key="w">{{ w }}</span>
          </div>
          <div class="visit-cal-grid">
            <button
              v-for="c in cells"
              :key="c.iso"
              type="button"
              class="visit-day"
              :class="{
                'visit-day--muted': !c.inMonth,
                'visit-day--selected': c.iso === selected,
                'visit-day--base': c.iso === baseDate,
              }"
              :disabled="!c.inMonth || c.iso < baseDate"
              :title="c.iso"
              @click="pick(c.iso)"
            >
              {{ c.day }}
            </button>
          </div>
        </div>

        <!-- 数字 + 单位 -->
        <div class="visit-offset">
          <label class="field">
            <span class="field-label">数字 + 单位（从基准日算起）</span>
            <div class="btn-row" style="gap: 6px">
              <input
                v-model.number="num"
                type="number"
                min="0"
                step="1"
                class="input num"
                style="width: 96px"
                @input="applyOffset"
              />
              <select v-model="unit" class="select" style="width: 88px" @change="applyOffset">
                <option v-for="u in UNITS" :key="u" :value="u">{{ UNIT_LABEL[u] }}</option>
              </select>
            </div>
          </label>
          <p class="page-note" style="margin-top: 10px">
            基准日 + {{ num === "" ? "?" : num }} {{ UNIT_LABEL[unit] }} =
            <b class="num">{{ offsetDate ?? "（无效）" }}</b>
          </p>
          <p class="visit-picked">
            选中的回访时间：<b class="num">{{ selected ?? "（未选择）" }}</b>
          </p>
        </div>
      </div>

      <div v-if="error" class="notice notice--alarm" style="margin-top: 12px">{{ error }}</div>

      <div class="btn-row" style="margin-top: 14px">
        <button class="btn btn--primary" type="button" :disabled="!canConfirm" @click="confirm">
          {{ busy ? "保存中…" : "确定" }}
        </button>
        <button class="btn" type="button" @click="emit('close')">取消</button>
      </div>
    </div>
  </Modal>
</template>
