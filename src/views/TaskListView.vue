<script setup lang="ts">
import { computed, nextTick, onMounted, ref } from "vue";
import {
  api,
  parseError,
  todayIso,
  type PatientInfo,
  type SaveResult,
  type TaskCard,
  type TaskList,
} from "../api";
import Modal from "../components/Modal.vue";
import PatientTimeline from "./PatientTimeline.vue";

const emit = defineEmits<{ changed: [] }>();

const list = ref<TaskList | null>(null);
const loading = ref(false);
const error = ref("");

/** 正在登记的卡片；null = 登记弹窗关闭。 */
const active = ref<TaskCard | null>(null);
const saving = ref(false);
const formError = ref("");
const result = ref<SaveResult | null>(null);

const form = ref({
  contactDate: todayIso(),
  status: "connected" as "connected" | "unreachable" | "wrong_number" | "refused",
  channel: "phone" as "phone" | "sms" | "wechat" | "visit",
  symptom: "",
  adherence: "",
  needRevisit: false,
  feedback: "",
  baseMode: "actual" as "plan" | "actual",
  endAfterVisit: false,
  // 下次回访时间：两种填法归一到同一个日期（留空 = 按模板规则推算）
  nextVisitMode: "calendar" as "calendar" | "interval",
  nextVisitDate: "",
  nextVisitNum: 3,
  nextVisitUnit: "month" as "day" | "week" | "month",
});

const UNIT_DAYS: Record<string, number> = { day: 1, week: 7, month: 30 };

/** 日期加 N 天（UTC 计算，避免时区把日期挪一天）。 */
function addDays(iso: string, n: number): string {
  const [y, m, d] = iso.split("-").map(Number);
  const dt = new Date(Date.UTC(y, m - 1, d + n));
  const p = (x: number) => String(x).padStart(2, "0");
  return `${dt.getUTCFullYear()}-${p(dt.getUTCMonth() + 1)}-${p(dt.getUTCDate())}`;
}

/** 下次回访时间：日历选的日期，或「回访时间 + 数字×单位」算出的日期。 */
const nextVisitResolved = computed<string | null>(() => {
  if (!isConnected.value || form.value.endAfterVisit) return null;
  if (form.value.nextVisitMode === "calendar") {
    return form.value.nextVisitDate || null;
  }
  const n = Number(form.value.nextVisitNum);
  if (!Number.isFinite(n) || n <= 0) return null;
  const unit = UNIT_DAYS[form.value.nextVisitUnit] ?? 1;
  return addDays(form.value.contactDate, Math.round(n * unit));
});

const CONNECT_LABEL: Record<string, string> = {
  connected: "接通",
  unreachable: "未接通",
  wrong_number: "号码错误",
  refused: "拒访",
};

const KIND_LABEL: Record<string, string> = {
  symptom: "症状随访",
  recheck: "复查提醒",
  revisit: "复诊提醒",
};

const isConnected = computed(() => form.value.status === "connected");

/** 非接通时临床字段整体置灰 —— 与后端 `editable_fields` 同一条规则。 */
const clinicalDisabled = computed(() => !isConnected.value);

// ---------- 时间线（FR-007：一条连续列表，今日居中） ----------

type TimelineItem =
  | { kind: "divider"; key: string; label: string }
  | { kind: "card"; key: string; card: TaskCard; bucket: "overdue" | "today" | "future" };

const today = todayIso();

/**
 * 列表 = `queue`（全部 pending 按 due_date 升序）原样渲染：逾期在上、今日居中、未来在下。
 * 在「今天」边界插一条分隔线，作为滚动归位的锚点。
 */
const timeline = computed<TimelineItem[]>(() => {
  const q = list.value?.queue ?? [];
  const out: TimelineItem[] = [];
  let dividerPlaced = false;
  for (const c of q) {
    const bucket: "overdue" | "today" | "future" =
      c.due_date < today ? "overdue" : c.due_date === today ? "today" : "future";
    if (!dividerPlaced && bucket !== "overdue") {
      out.push({ kind: "divider", key: "today-divider", label: `今天 · ${today}` });
      dividerPlaced = true;
    }
    out.push({ kind: "card", key: c.uuid, card: c, bucket });
  }
  if (!dividerPlaced) {
    out.push({ kind: "divider", key: "today-divider", label: `今天 · ${today}` });
  }
  return out;
});

const wheelEl = ref<HTMLElement | null>(null);
/** 首次加载后是否已经归位过（之后刷新保留滚动位置，不再重滚）。 */
let anchored = false;

/** 滚到「今天」分隔线并居中（老虎机式吸附：一次停一条）。 */
function scrollToToday(behavior: ScrollBehavior) {
  const el = wheelEl.value;
  if (!el) return;
  const target = el.querySelector<HTMLElement>('[data-anchor="today"]');
  target?.scrollIntoView({ block: "center", behavior });
}

async function load(keepScroll = false) {
  const prev = keepScroll && wheelEl.value ? wheelEl.value.scrollTop : null;
  loading.value = true;
  try {
    list.value = await api.listTasks();
    error.value = "";
  } catch (e) {
    error.value = parseError(e).message;
  } finally {
    loading.value = false;
  }
  await nextTick();
  if (prev !== null && wheelEl.value) {
    wheelEl.value.scrollTop = prev;
  } else if (!anchored) {
    anchored = true;
    scrollToToday("smooth");
  }
}

function open(card: TaskCard) {
  active.value = card;
  result.value = null;
  formError.value = "";
  form.value = {
    contactDate: todayIso(),
    status: "connected",
    channel: "phone",
    symptom: "",
    adherence: "",
    needRevisit: false,
    feedback: "",
    baseMode: "actual",
    endAfterVisit: false,
    nextVisitMode: "calendar",
    nextVisitDate: "",
    nextVisitNum: 3,
    nextVisitUnit: "month",
  };
}

function close() {
  active.value = null;
  result.value = null;
  formError.value = "";
}

async function save() {
  if (!active.value) return;
  saving.value = true;
  formError.value = "";
  try {
    const r = await api.register({
      taskUuid: active.value.uuid,
      contactDate: form.value.contactDate,
      status: form.value.status,
      channel: form.value.channel,
      symptom: form.value.symptom,
      adherence: form.value.adherence,
      needRevisit: form.value.needRevisit,
      feedback: form.value.feedback,
      nextVisit: nextVisitResolved.value,
      endAfterVisit: form.value.endAfterVisit,
      baseMode: form.value.baseMode,
    });
    result.value = r;
    emit("changed");
    await load(true);
  } catch (e) {
    formError.value = parseError(e).message;
  } finally {
    saving.value = false;
  }
}

/** 患者信息：该行对应的那份报告（病人号 / 门诊号 / 电话号码 / 报告时间 / 报告结论）。 */
const activeInfo = computed<PatientInfo | null>(() => {
  const c = active.value;
  if (!c) return null;
  return {
    patient_no: c.patient_no,
    outpatient_no: c.outpatient_no,
    phone: c.phone,
    report_date: c.report_date,
    report_conclusion: c.report_conclusion,
  };
});

const BRANCH_LABEL: Record<string, string> = {
  next: "已生成下一次随访",
  redial: "未接通，已排入次日重拨",
  end: "已结束随访，不再生成后继",
};

/** 报告时间：真表的列；没有时退回就诊日期。 */
function reportWhen(c: TaskCard): string {
  return c.report_date ?? c.visit_date;
}

onMounted(() => load());
</script>

<template>
  <div>
    <header class="page-head">
      <div>
        <h1 class="page-title">待回访列表</h1>
        <p
          class="page-note"
          title="全部待办按到期日排成一条时间线：逾期在上、今日居中、未来在下。默认定位在今日；向上滚动看逾期患者，向下滚动看未来队列。右侧按钮可一键回到今日。点一行打开合并弹窗：左栏患者信息与病历，右栏回访登记。"
        >
          全部待办按到期日排成一条时间线：逾期在上、今日居中、未来在下。默认定位在今日；向上滚动看逾期患者，向下滚动看未来队列。
        </p>
      </div>
      <button class="btn" :disabled="loading" @click="load(true)">
        {{ loading ? "读取中…" : "刷新" }}
      </button>
    </header>

    <div v-if="error" class="notice notice--alarm">{{ error }}</div>

    <div v-if="list && list.queue.length === 0 && !loading" class="sheet">
      <div class="empty">
        <span class="empty-mark">今日无待访</span>
        没有待回访的任务。明天再看，或者先导入一批新名单。
      </div>
    </div>

    <div v-else class="wheel-wrap">
      <div ref="wheelEl" class="wheel" aria-label="待回访时间线">
        <template v-for="it in timeline" :key="it.key">
          <div v-if="it.kind === 'divider'" class="wheel-divider" data-anchor="today">
            <span class="wheel-divider-rule" />
            <span class="wheel-divider-label">{{ it.label }}</span>
            <span class="wheel-divider-rule" />
          </div>
          <div
            v-else
            class="wheel-item"
            :class="{
              'wheel-item--overdue': it.bucket === 'overdue',
              'wheel-item--today': it.bucket === 'today',
            }"
            @click="open(it.card)"
          >
            <div class="wheel-when">
              <span class="num wheel-due">{{ it.card.due_date }}</span>
              <span v-if="it.bucket === 'overdue'" class="cell-days">
                逾期 {{ it.card.days_overdue }} 天
              </span>
              <span v-else-if="it.bucket === 'today'" class="tag tag--today">今日</span>
              <span v-else class="tag">还有 {{ -it.card.days_overdue }} 天</span>
            </div>

            <div class="wheel-who">
              <div>
                <span class="cell-name">{{ it.card.patient_name }}</span>
                <span class="cell-muted num wheel-id">
                  {{ it.card.patient_no ?? "—" }} · {{ it.card.phone ?? "—" }}
                </span>
              </div>
              <div class="cell-muted wheel-report" :title="it.card.report_conclusion ?? ''">
                <span class="num">{{ reportWhen(it.card) }}</span>
                · {{ it.card.report_conclusion ?? "—" }}
              </div>
            </div>

            <div class="wheel-node">
              <span class="tag">{{ it.card.template_name }}</span>
              <span class="cell-muted" style="font-size: 11.5px; margin-left: 6px">
                第 {{ it.card.node_seq }} 次 · {{ KIND_LABEL[it.card.task_kind] }}
              </span>
            </div>

            <div class="btn-row wheel-actions">
              <span class="btn btn--ghost">病历 · 登记 →</span>
            </div>
          </div>
        </template>
      </div>

      <!-- 右侧悬浮：回到今日（居中） -->
      <button class="wheel-recenter" title="回到今日" @click="scrollToToday('smooth')">
        <span class="wheel-recenter-mark">今</span>
        <span class="wheel-recenter-text">回到今日</span>
      </button>
    </div>

    <!-- 合并弹窗：标题 = 该行；左栏 患者信息 + 病历，右栏 回访登记，竖线隔开 -->
    <Modal
      :open="active !== null"
      :title="`${active?.patient_name ?? ''}${active?.patient_no ? ' · ' + active.patient_no : ''}`"
      wide
      @close="close"
    >
      <template v-if="active">
        <div class="modal-split">
          <!-- 左栏：患者信息 + 病历（FR-012） -->
          <div class="modal-split-left">
            <PatientTimeline :patient-uuid="active.patient_uuid" heading="病历" :info="activeInfo" />
          </div>

          <!-- 右栏：回访登记 -->
          <div class="modal-split-right">
        <!-- 报告信息：决定怎么回访的全部上下文 -->
        <div class="notice" style="margin-bottom: 14px">
          <div>
            <strong>报告时间</strong> <span class="num">{{ reportWhen(active) }}</span>
            <template v-if="active.patient_no">
              · <strong>病人号</strong> <span class="num">{{ active.patient_no }}</span>
            </template>
            <template v-if="active.outpatient_no">
              · <strong>门诊号</strong> <span class="num">{{ active.outpatient_no }}</span>
            </template>
            <template v-if="active.phone">
              · <strong>电话</strong> <span class="num">{{ active.phone }}</span>
            </template>
          </div>
          <div v-if="active.report_conclusion" style="margin-top: 4px">
            <strong>报告结论</strong>：{{ active.report_conclusion }}
          </div>
        </div>

        <div v-if="result" class="notice notice--ok">
          <strong>{{ BRANCH_LABEL[result.branch] }}</strong>
          <div v-if="result.next_due" class="num" style="margin-top: 4px">
            下次到期：{{ result.next_due }}
          </div>
          <div style="margin-top: 4px">{{ result.explain }}</div>
        </div>

        <div v-if="formError" class="notice notice--alarm">{{ formError }}</div>

        <div class="form-grid" style="margin-bottom: 14px">
          <label class="field">
            <span class="field-label">回访时间（必填）</span>
            <input v-model="form.contactDate" type="date" class="input num" />
          </label>
          <label class="field">
            <span class="field-label">接通状态（默认接通）</span>
            <select v-model="form.status" class="select">
              <option v-for="(label, key) in CONNECT_LABEL" :key="key" :value="key">
                {{ label }}
              </option>
            </select>
          </label>
          <label class="field">
            <span class="field-label">回访方式（可选）</span>
            <select v-model="form.channel" class="select">
              <option value="phone">电话</option>
              <option value="sms">短信</option>
              <option value="wechat">微信</option>
              <option value="visit">来诊</option>
            </select>
          </label>
          <label class="field">
            <span class="field-label">下一周期基准</span>
            <select v-model="form.baseMode" class="select" :disabled="clinicalDisabled">
              <option value="actual">按实际（本次回访日）</option>
              <option value="plan">按计划（上次应访日）</option>
            </select>
          </label>
        </div>

        <label class="field" style="margin-bottom: 14px">
          <span class="field-label">回访反馈（主字段，接通时必填）</span>
          <textarea
            v-model="form.feedback"
            class="textarea"
            :disabled="clinicalDisabled"
            placeholder="一句话写下这次回访的情况（对应真表的「回访反馈」列）"
          />
        </label>

        <div class="form-grid" style="margin-bottom: 14px">
          <label class="field">
            <span class="field-label">症状（可选标签）</span>
            <input
              v-model="form.symptom"
              class="input"
              :disabled="clinicalDisabled"
              placeholder="缓解 / 加重 / 无反酸…"
            />
          </label>
          <label class="field">
            <span class="field-label">用药依从（可选标签）</span>
            <input
              v-model="form.adherence"
              class="input"
              :disabled="clinicalDisabled"
              placeholder="规律 / 间断 / 已停"
            />
          </label>
        </div>

        <div class="btn-row" style="margin-bottom: 14px">
          <label class="btn-row" style="gap: 6px; font-size: 13px; color: var(--ink-soft)">
            <input v-model="form.needRevisit" type="checkbox" :disabled="clinicalDisabled" />
            需复诊
          </label>
        </div>

        <!-- 下次回访时间：两种填法（日历 / 数字+单位），都归一到同一个日期 -->
        <div class="form-grid" style="margin-bottom: 14px">
          <div class="field">
            <span class="field-label">下次回访时间（留空 = 按模板推算）</span>
            <div class="btn-row" style="gap: 6px">
              <select
                v-model="form.nextVisitMode"
                class="select"
                style="width: 122px"
                :disabled="clinicalDisabled"
              >
                <option value="calendar">日历选日期</option>
                <option value="interval">数字 + 单位</option>
              </select>
              <template v-if="form.nextVisitMode === 'calendar'">
                <input
                  v-model="form.nextVisitDate"
                  type="date"
                  class="input num"
                  style="width: 168px"
                  :disabled="clinicalDisabled"
                />
              </template>
              <template v-else>
                <input
                  v-model.number="form.nextVisitNum"
                  type="number"
                  min="1"
                  class="input num"
                  style="width: 84px"
                  :disabled="clinicalDisabled"
                />
                <select
                  v-model="form.nextVisitUnit"
                  class="select"
                  style="width: 84px"
                  :disabled="clinicalDisabled"
                >
                  <option value="day">天</option>
                  <option value="week">周</option>
                  <option value="month">月</option>
                </select>
              </template>
            </div>
          </div>
          <div class="field">
            <span class="field-label">算出的下次回访日</span>
            <div class="num" style="height: 36px; line-height: 36px; color: var(--ink-soft)">
              {{ nextVisitResolved ?? "（按模板推算）" }}
            </div>
          </div>
        </div>

        <div class="btn-row" style="margin-bottom: 14px">
          <label class="btn-row" style="gap: 6px; font-size: 13px; color: var(--ink-soft)">
            <input v-model="form.endAfterVisit" type="checkbox" :disabled="clinicalDisabled" />
            结束随访（不再生成后继）
          </label>
        </div>

        <div class="btn-row">
          <button class="btn btn--primary" :disabled="saving" @click="save">
            {{ saving ? "保存中…" : "保存登记" }}
          </button>
          <button class="btn" @click="close">取消</button>
        </div>

        <p class="page-note" style="margin-top: 12px">
          最少只填<strong>回访时间 + 回访反馈</strong>两格就能保存。未接通 / 号码错误 / 拒访一律排入
          <strong>次日重拨</strong>，与模板间隔无关；拒访不等于结束随访。
        </p>
          </div>
        </div>
      </template>
    </Modal>
  </div>
</template>
