<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { api, parseError, type PatientInfo, type Timeline } from "../api";

const props = defineProps<{
  patientUuid: string | null;
  /** 小标题：默认「{姓名} 的病历」；合并弹窗里传「病历」（弹窗标题已含姓名，不再重复）。 */
  heading?: string;
  /** 患者信息：不传则用时间线接口返回的（最近一次就诊）；待回访列表传该行任务卡上的五列。 */
  info?: PatientInfo | null;
}>();

const timeline = ref<Timeline | null>(null);
const loading = ref(false);
const error = ref("");

/** 按链分组：同一 visit 的条目归到一起，但整体仍按时间倒序（最近的在最上）。 */
const groups = computed(() => {
  if (!timeline.value) return [];
  const order: string[] = [];
  const byChain = new Map<string, { label: string; voided: boolean; items: typeof timeline.value.entries }>();
  for (const e of timeline.value.entries) {
    let g = byChain.get(e.chain_label);
    if (!g) {
      g = { label: e.chain_label, voided: e.voided, items: [] };
      byChain.set(e.chain_label, g);
      order.push(e.chain_label);
    }
    g.items.push(e);
  }
  return order.map((k) => byChain.get(k)!);
});

const showInfo = computed<PatientInfo | null>(() => props.info ?? timeline.value?.patient_info ?? null);

const KIND_MARK: Record<string, string> = {
  visit: "诊",
  task: "约",
  record: "访",
};

async function load() {
  if (!props.patientUuid) {
    timeline.value = null;
    return;
  }
  loading.value = true;
  error.value = "";
  try {
    timeline.value = await api.timeline(props.patientUuid);
  } catch (e) {
    error.value = parseError(e).message;
    timeline.value = null;
  } finally {
    loading.value = false;
  }
}

watch(() => props.patientUuid, load, { immediate: true });
</script>

<template>
  <div>
    <div v-if="error" class="notice notice--alarm">{{ error }}</div>

    <div v-if="loading" class="empty">读取病历…</div>

    <template v-else-if="timeline">
      <!-- 患者信息：真表那一行的五列（病人号 / 门诊号 / 电话号码 / 报告时间 / 报告结论） -->
      <div v-if="showInfo" class="patient-info">
        <div class="patient-info-cell">
          <span class="field-label">病人号</span>
          <span class="num">{{ showInfo.patient_no ?? "—" }}</span>
        </div>
        <div class="patient-info-cell">
          <span class="field-label">门诊号</span>
          <span class="num">{{ showInfo.outpatient_no ?? "—" }}</span>
        </div>
        <div class="patient-info-cell">
          <span class="field-label">电话号码</span>
          <span class="num">{{ showInfo.phone ?? "—" }}</span>
        </div>
        <div class="patient-info-cell">
          <span class="field-label">报告时间</span>
          <span class="num">{{ showInfo.report_date ?? "—" }}</span>
        </div>
        <div class="patient-info-cell patient-info-cell--wide">
          <span class="field-label">报告结论</span>
          <span>{{ showInfo.report_conclusion ?? "—" }}</span>
        </div>
      </div>

      <div class="section-head" style="margin-bottom: 12px">
        <h2 class="section-title">{{ heading ?? `${timeline.patient_name} 的病历` }}</h2>
        <span class="section-count">
          {{ timeline.chains }} 条就诊链 · {{ timeline.entries.length }} 条记录
        </span>
        <div class="section-rule" />
      </div>

      <p v-if="timeline.chains > 1" class="page-note" style="margin-bottom: 14px">
        两次就诊是<strong>两条互不影响的链</strong>：就诊 A 的回访不会串到就诊 B 上。
      </p>

      <div
        v-for="(g, gi) in groups"
        :key="g.label"
        class="sheet reveal"
        :style="{ padding: '14px 16px', marginBottom: '16px', opacity: g.voided ? 0.55 : 1 }"
      >
        <div class="section-head" style="margin-bottom: 8px">
          <h3 class="section-title" style="font-size: 14px">{{ g.label }}</h3>
          <span v-if="g.voided" class="tag tag--alarm">已作废</span>
          <div class="section-rule" />
          <span class="section-count">{{ g.items.length }} 条</span>
        </div>

        <table class="ledger">
          <tbody>
            <tr v-for="(e, ei) in g.items" :key="`${gi}-${ei}`">
              <td class="num cell-muted" style="width: 104px">{{ e.at }}</td>
              <td style="width: 30px">
                <span class="tag" :class="{ 'tag--ok': e.kind === 'record' }">
                  {{ KIND_MARK[e.kind] }}
                </span>
              </td>
              <td>{{ e.summary }}</td>
            </tr>
          </tbody>
        </table>
      </div>

      <div v-if="!timeline.entries.length" class="empty">
        <span class="empty-mark">还没有病历</span>
        这位患者导进来之后还没有就诊与回访记录。
      </div>
    </template>

    <div v-else class="empty">
      <span class="empty-mark">选择一位患者</span>
      在左侧检索并点一行，这里显示他的完整病历。
    </div>
  </div>
</template>
