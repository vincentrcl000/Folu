<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import {
  api,
  parseError,
  todayIso,
  type SaveResult,
  type TaskCard,
  type TaskList,
} from "../api";

const emit = defineEmits<{ changed: [] }>();

const list = ref<TaskList | null>(null);
const loading = ref(false);
const error = ref("");

/** 正在登记的卡片；null = 表单关闭。 */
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

async function load() {
  loading.value = true;
  try {
    list.value = await api.listTasks();
    error.value = "";
  } catch (e) {
    error.value = parseError(e).message;
  } finally {
    loading.value = false;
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
    await load();
  } catch (e) {
    formError.value = parseError(e).message;
  } finally {
    saving.value = false;
  }
}

const BRANCH_LABEL: Record<string, string> = {
  next: "已生成下一次随访",
  redial: "未接通，已排入次日重拨",
  end: "已结束随访，不再生成后继",
};

/** 报告时间：真表的列；没有时退回就诊日期。 */
function reportWhen(c: TaskCard): string {
  return c.report_date ?? c.visit_date;
}

onMounted(load);
</script>

<template>
  <div>
    <header class="page-head">
      <div>
        <h1 class="page-title">今日与逾期</h1>
        <p
          class="page-note"
          title="今日待办与逾期待办是互不相交的两个集合。逾期用左红线标出，按到期日升序 —— 最该先打的排在最上。列表按医生真实登记表的列排：病人号、门诊号、报告时间、报告结论。"
        >
          今日待办与逾期待办是互不相交的两个集合。逾期用左红线标出，按到期日升序 ——
          最该先打的排在最上。列表按医生真实登记表的列排：病人号、门诊号、报告时间、报告结论。
        </p>
      </div>
      <button class="btn" :disabled="loading" @click="load">
        {{ loading ? "读取中…" : "刷新" }}
      </button>
    </header>

    <div v-if="error" class="notice notice--alarm">{{ error }}</div>

    <!-- 登记面板 -->
    <section v-if="active" class="sheet reveal" style="padding: 18px 20px; margin-bottom: 26px">
      <div class="section-head">
        <h2 class="section-title">
          登记回访 · {{ active.patient_name }}
          <span class="cell-muted num" style="font-size: 12px; margin-left: 6px">
            {{ active.phone ?? "无手机号" }}
          </span>
        </h2>
        <div class="section-rule" />
        <button class="btn btn--ghost" @click="close">收起</button>
      </div>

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

      <p
        class="page-note"
        style="margin-top: 12px"
        title="最少只填回访时间 + 回访反馈两格就能保存。未接通 / 号码错误 / 拒访一律排入次日重拨，与模板间隔无关；拒访不等于结束随访。"
      >
        最少只填<strong>回访时间 + 回访反馈</strong>两格就能保存。未接通 / 号码错误 / 拒访一律排入
        <strong>次日重拨</strong>，与模板间隔无关；拒访不等于结束随访。
      </p>
    </section>

    <template v-if="list">
      <!-- 逾期 -->
      <section v-if="list.overdue.length" class="section reveal">
        <div class="section-head">
          <h2 class="section-title">逾期</h2>
          <span class="tag tag--alarm">{{ list.overdue.length }}</span>
          <div class="section-rule" />
        </div>
        <div class="sheet" style="overflow: hidden">
          <table class="ledger">
            <thead>
              <tr>
                <th style="width: 88px">逾期</th>
                <th>病人 · 病人号</th>
                <th style="width: 108px">报告时间</th>
                <th>报告结论</th>
                <th style="width: 108px">门诊号</th>
                <th style="width: 102px">到期日</th>
                <th>随访节点</th>
                <th style="width: 88px"></th>
              </tr>
            </thead>
            <tbody>
              <tr
                v-for="c in list.overdue"
                :key="c.uuid"
                class="is-overdue"
                style="cursor: pointer"
                @click="open(c)"
              >
                <td class="cell-days">{{ c.days_overdue }} 天</td>
                <td>
                  <span class="cell-name">{{ c.patient_name }}</span>
                  <div class="cell-muted num" style="font-size: 11.5px; margin-top: 2px">
                    {{ c.patient_no ?? "—" }} · {{ c.phone ?? "—" }}
                  </div>
                </td>
                <td class="num cell-muted">{{ reportWhen(c) }}</td>
                <td class="cell-muted" :title="c.report_conclusion ?? ''">
                  <span class="ellipsis">{{ c.report_conclusion ?? "—" }}</span>
                </td>
                <td class="num cell-muted">{{ c.outpatient_no ?? "—" }}</td>
                <td class="num cell-muted">{{ c.due_date }}</td>
                <td>
                  <span class="tag">{{ c.template_name }}</span>
                  <span class="cell-muted" style="margin-left: 6px">
                    第 {{ c.node_seq }} 次 · {{ KIND_LABEL[c.task_kind] }}
                  </span>
                </td>
                <td>
                  <span class="btn btn--ghost">登记 →</span>
                </td>
              </tr>
            </tbody>
          </table>
        </div>
      </section>

      <!-- 今日 -->
      <section class="section reveal">
        <div class="section-head">
          <h2 class="section-title">今日</h2>
          <span class="tag tag--today">{{ list.today.length }}</span>
          <div class="section-rule" />
        </div>
        <div v-if="!list.today.length" class="sheet">
          <div class="empty">
            <span class="empty-mark">今日无待访</span>
            没有到期的回访任务。明天再看，或者先导入一批新名单。
          </div>
        </div>
        <div v-else class="sheet" style="overflow: hidden">
          <table class="ledger">
            <thead>
              <tr>
                <th>病人 · 病人号</th>
                <th style="width: 108px">报告时间</th>
                <th>报告结论</th>
                <th style="width: 108px">门诊号</th>
                <th style="width: 102px">到期日</th>
                <th>随访节点</th>
                <th style="width: 88px"></th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="c in list.today" :key="c.uuid" style="cursor: pointer" @click="open(c)">
                <td>
                  <span class="cell-name">{{ c.patient_name }}</span>
                  <div class="cell-muted num" style="font-size: 11.5px; margin-top: 2px">
                    {{ c.patient_no ?? "—" }} · {{ c.phone ?? "—" }}
                  </div>
                </td>
                <td class="num cell-muted">{{ reportWhen(c) }}</td>
                <td class="cell-muted" :title="c.report_conclusion ?? ''">
                  <span class="ellipsis">{{ c.report_conclusion ?? "—" }}</span>
                </td>
                <td class="num cell-muted">{{ c.outpatient_no ?? "—" }}</td>
                <td class="num cell-muted">{{ c.due_date }}</td>
                <td>
                  <span class="tag">{{ c.template_name }}</span>
                  <span class="cell-muted" style="margin-left: 6px">
                    第 {{ c.node_seq }} 次 · {{ KIND_LABEL[c.task_kind] }}
                  </span>
                </td>
                <td><span class="btn btn--ghost">登记 →</span></td>
              </tr>
            </tbody>
          </table>
        </div>
      </section>

      <!-- 未来 -->
      <section v-if="list.upcoming.length" class="section reveal">
        <div class="section-head">
          <h2 class="section-title">未来 7 天</h2>
          <span class="section-count">{{ list.upcoming.length }} 条</span>
          <div class="section-rule" />
        </div>
        <div class="sheet" style="overflow: hidden">
          <table class="ledger">
            <thead>
              <tr>
                <th>病人 · 病人号</th>
                <th style="width: 108px">报告时间</th>
                <th>报告结论</th>
                <th style="width: 102px">到期日</th>
                <th>随访节点</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="c in list.upcoming" :key="c.uuid">
                <td>
                  <span class="cell-name">{{ c.patient_name }}</span>
                  <span class="cell-muted num" style="font-size: 11.5px; margin-left: 8px">
                    {{ c.patient_no ?? "" }}
                  </span>
                </td>
                <td class="num cell-muted">{{ reportWhen(c) }}</td>
                <td class="cell-muted" :title="c.report_conclusion ?? ''">
                  <span class="ellipsis">{{ c.report_conclusion ?? "—" }}</span>
                </td>
                <td class="num cell-muted">{{ c.due_date }}</td>
                <td>
                  <span class="tag">{{ c.template_name }}</span>
                  <span class="cell-muted" style="margin-left: 6px">第 {{ c.node_seq }} 次</span>
                </td>
              </tr>
            </tbody>
          </table>
        </div>
      </section>

      <!-- 回访队列：全部 pending 按到期日升序（含 7 天以外，登记时定的下次回访时间排在这里） -->
      <section v-if="list.queue.length" class="section reveal">
        <div class="section-head">
          <h2 class="section-title">回访队列</h2>
          <span class="section-count">{{ list.queue.length }} 条 · 按到期日升序</span>
          <div class="section-rule" />
        </div>
        <div class="sheet" style="overflow: hidden">
          <table class="ledger">
            <thead>
              <tr>
                <th style="width: 102px">到期日</th>
                <th>病人 · 病人号</th>
                <th>报告结论</th>
                <th>随访节点</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="c in list.queue" :key="c.uuid" style="cursor: pointer" @click="open(c)">
                <td class="num cell-muted">{{ c.due_date }}</td>
                <td>
                  <span class="cell-name">{{ c.patient_name }}</span>
                  <span class="cell-muted num" style="font-size: 11.5px; margin-left: 8px">
                    {{ c.patient_no ?? "" }}
                  </span>
                </td>
                <td class="cell-muted" :title="c.report_conclusion ?? ''">
                  <span class="ellipsis">{{ c.report_conclusion ?? "—" }}</span>
                </td>
                <td>
                  <span class="tag">{{ c.template_name }}</span>
                  <span class="cell-muted" style="margin-left: 6px">第 {{ c.node_seq }} 次</span>
                </td>
              </tr>
            </tbody>
          </table>
        </div>
      </section>
    </template>

    <div v-else-if="!loading" class="sheet">
      <div class="empty">
        <span class="empty-mark">还没有数据</span>
        先到「导入名单」把 Excel 导进来，任务会自动按模板排好。
      </div>
    </div>
  </div>
</template>
