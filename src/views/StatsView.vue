<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { api, monthIso, parseError, type MonthStats } from "../api";

const month = ref(monthIso());
const stats = ref<MonthStats | null>(null);
const loading = ref(false);
const error = ref("");

const CONNECT_LABEL: Record<string, string> = {
  connected: "接通",
  unreachable: "未接通",
  wrong_number: "号码错误",
  refused: "拒访",
};

const ratePct = computed(() =>
  stats.value ? Math.round(stats.value.connect_rate * 1000) / 10 : 0
);

async function load() {
  loading.value = true;
  try {
    stats.value = await api.monthSummary(month.value);
    error.value = "";
  } catch (e) {
    error.value = parseError(e).message;
    stats.value = null;
  } finally {
    loading.value = false;
  }
}

function shift(delta: number) {
  const [y, m] = month.value.split("-").map(Number);
  const d = new Date(y, m - 1 + delta, 15);
  month.value = `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-15`;
  void load();
}

onMounted(load);
</script>

<template>
  <div>
    <header class="page-head">
      <div>
        <h1 class="page-title">月度统计</h1>
        <p class="page-note">
          月边界按日历月划分，不是「+30 天」—— 1 月 31 日只属 1 月，2 月 1 日只属 2 月，跨月不重不漏。
        </p>
      </div>
      <div class="btn-row">
        <button class="btn" @click="shift(-1)">← 上月</button>
        <input v-model="month" type="date" class="input num" style="width: 148px" @change="load" />
        <button class="btn" @click="shift(1)">下月 →</button>
      </div>
    </header>

    <div v-if="error" class="notice notice--alarm">{{ error }}</div>

    <template v-if="stats">
      <div class="stat-row reveal" style="margin-bottom: 24px">
        <div class="stat" style="cursor: default">
          <span class="stat-label">应访</span>
          <span class="stat-value">{{ stats.due }}</span>
          <span class="stat-hint">到期日在本月</span>
        </div>
        <div class="stat" style="cursor: default">
          <span class="stat-label">已访</span>
          <span class="stat-value" style="color: var(--ok)">{{ stats.visited }}</span>
          <span class="stat-hint">本月回访且接通</span>
        </div>
        <div class="stat" style="cursor: default">
          <span class="stat-label">未访</span>
          <span class="stat-value">{{ stats.not_visited }}</span>
          <span class="stat-hint">含还没到期的</span>
        </div>
        <div class="stat" :class="{ 'stat--alarm': stats.lost > 0 }" style="cursor: default">
          <span class="stat-label">失访</span>
          <span class="stat-value">{{ stats.lost }}</span>
          <span class="stat-hint">已逾期且没访</span>
        </div>
        <div class="stat" style="cursor: default">
          <span class="stat-label">接通率</span>
          <span class="stat-value">{{ ratePct }}<span style="font-size: 15px">%</span></span>
          <span class="stat-hint">已访 ÷ 本月全部回访</span>
        </div>
      </div>

      <section v-if="stats.by_template.length" class="section reveal">
        <div class="section-head">
          <h2 class="section-title">按随访模板</h2>
          <div class="section-rule" />
        </div>
        <div class="sheet" style="overflow: hidden">
          <table class="ledger">
            <thead>
              <tr>
                <th>模板</th>
                <th style="width: 120px">任务数</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="[name, n] in stats.by_template" :key="name">
                <td class="cell-name">{{ name }}</td>
                <td class="num">{{ n }}</td>
              </tr>
            </tbody>
          </table>
        </div>
      </section>

      <section v-if="stats.by_connect.length" class="section reveal">
        <div class="section-head">
          <h2 class="section-title">按接通状态</h2>
          <div class="section-rule" />
        </div>
        <div class="sheet" style="overflow: hidden">
          <table class="ledger">
            <thead>
              <tr>
                <th>状态</th>
                <th style="width: 120px">次数</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="[k, n] in stats.by_connect" :key="k">
                <td>
                  <span class="tag" :class="{ 'tag--ok': k === 'connected' }">
                    {{ CONNECT_LABEL[k] ?? k }}
                  </span>
                </td>
                <td class="num">{{ n }}</td>
              </tr>
            </tbody>
          </table>
        </div>
      </section>

      <p class="caliber">{{ stats.caliber }}</p>
    </template>

    <div v-else-if="!loading" class="sheet">
      <div class="empty">
        <span class="empty-mark">本月还没有数据</span>
        导入名单并开始登记后，这里会出现应访、已访、失访与接通率。
      </div>
    </div>
  </div>
</template>
