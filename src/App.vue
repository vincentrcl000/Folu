<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import { api, parseError, type Counts, type TaskList } from "./api";
import TaskListView from "./views/TaskListView.vue";
import ImportView from "./views/ImportView.vue";
import StatsView from "./views/StatsView.vue";
import SearchView from "./views/SearchView.vue";
import SettingsView from "./views/SettingsView.vue";

type ViewKey = "tasks" | "import" | "stats" | "search" | "settings";

const views = [
  { key: "tasks", label: "待回访列表" },
  { key: "import", label: "导入名单" },
  { key: "stats", label: "月度统计" },
  { key: "search", label: "检索病人" },
  { key: "settings", label: "数据与设置" },
] as const;

const current = ref<ViewKey>("tasks");
const counts = ref<Counts | null>(null);
const list = ref<TaskList | null>(null);
const loadError = ref("");

/** 侧栏里「待办」的数字：逾期 + 今日，这是医生的第一眼信息。 */
const pendingTotal = computed(() => {
  if (!list.value) return null;
  return list.value.today.length + list.value.overdue.length;
});

const overdueTotal = computed(() => list.value?.overdue.length ?? 0);

const healthNote = computed(() => {
  if (!list.value) return "";
  return list.value.disjoint ? "" : "三桶自检异常：同一任务出现在多个桶里";
});

async function refresh() {
  try {
    const [c, l] = await Promise.all([api.counts(), api.listTasks()]);
    counts.value = c;
    list.value = l;
    loadError.value = "";
  } catch (e) {
    const err = parseError(e);
    loadError.value = err.message;
  }
}

/** 跨天检测：本地日期一变就重算角标（FR-008）。 */
let lastDay = new Date().getDate();
let timer: number | undefined;

function tick() {
  const d = new Date().getDate();
  if (d !== lastDay) {
    lastDay = d;
    void refresh();
  }
}

onMounted(() => {
  void refresh();
  timer = window.setInterval(tick, 60_000);
});

onUnmounted(() => {
  if (timer) window.clearInterval(timer);
});

const viewComponents = {
  tasks: TaskListView,
  import: ImportView,
  stats: StatsView,
  search: SearchView,
  settings: SettingsView,
} as const;
</script>

<template>
  <div class="shell">
    <aside class="rail">
      <div class="brand">
        <div class="brand-mark">回 访 台 账</div>
        <div class="brand-sub">FOLU · 消化科</div>
      </div>

      <nav class="nav">
        <button
          v-for="v in views"
          :key="v.key"
          class="nav-item"
          :aria-current="current === v.key ? 'page' : undefined"
          @click="current = v.key"
        >
          <span>{{ v.label }}</span>
          <span v-if="v.key === 'tasks' && pendingTotal !== null" class="nav-count">
            {{ pendingTotal }}
          </span>
        </button>
      </nav>

      <div class="rail-foot">
        <div v-if="overdueTotal > 0" class="tag tag--alarm">逾期 {{ overdueTotal }}</div>
        <div v-else-if="pendingTotal === 0" class="tag tag--ok">今日已清</div>
        <div v-if="counts" style="margin-top: 10px">
          <div class="num">{{ counts.patient }} 名病人</div>
          <div class="num">{{ counts.task }} 条任务</div>
        </div>
      </div>
    </aside>

    <main class="main">
      <div v-if="loadError" class="notice notice--alarm">
        读取本地库失败：{{ loadError }}
        <button class="btn btn--ghost" @click="refresh">重试</button>
      </div>
      <div v-if="healthNote" class="notice notice--alarm">{{ healthNote }}</div>

      <component :is="viewComponents[current]" @changed="refresh" />
    </main>
  </div>
</template>
