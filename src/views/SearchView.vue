<script setup lang="ts">
import { ref } from "vue";
import { save } from "@tauri-apps/plugin-dialog";
import { api, parseError } from "../api";
import PatientTimeline from "./PatientTimeline.vue";

const form = ref({ name: "", phone: "", diagnosis: "", status: "" });
const rows = ref<[string, string, string | null][]>([]);
const searched = ref(false);
/** 当前选中的病人：点一行即展开他的完整病史（FR-012）。 */
const selected = ref<string | null>(null);
const busy = ref(false);
const error = ref("");
const notice = ref("");

async function run() {
  busy.value = true;
  error.value = "";
  notice.value = "";
  try {
    rows.value = await api.search({
      name: form.value.name || undefined,
      phone: form.value.phone || undefined,
      diagnosis: form.value.diagnosis || undefined,
      status: form.value.status || undefined,
    });
    searched.value = true;
  } catch (e) {
    error.value = parseError(e).message;
  } finally {
    busy.value = false;
  }
}

function reset() {
  form.value = { name: "", phone: "", diagnosis: "", status: "" };
  rows.value = [];
  searched.value = false;
  selected.value = null;
}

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
        <h1 class="page-title">检索病人</h1>
        <p class="page-note">
          所有筛选条件都是「并且」：加一个条件，结果只会变少不会变多 —— 这样你才敢用筛选。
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
      </div>
    </div>

    <section v-if="searched" class="section reveal">
      <div class="section-head">
        <h2 class="section-title">结果</h2>
        <span class="section-count">{{ rows.length }} 人</span>
        <div class="section-rule" />
      </div>
      <div v-if="rows.length" class="sheet" style="overflow: hidden">
        <table class="ledger">
          <thead>
            <tr>
              <th>姓名</th>
              <th>手机号</th>
              <th></th>
            </tr>
          </thead>
          <tbody>
            <tr
              v-for="[uuid, name, phone] in rows"
              :key="uuid"
              style="cursor: pointer"
              :class="{ 'is-overdue': selected === uuid }"
              @click="selected = selected === uuid ? null : uuid"
            >
              <td class="cell-name">{{ name }}</td>
              <td class="num cell-muted">{{ phone ?? "—" }}</td>
              <td style="width: 88px">
                <span class="btn btn--ghost">
                  {{ selected === uuid ? "收起" : "病史 →" }}
                </span>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
      <div v-else class="sheet">
        <div class="empty">
          <span class="empty-mark">没有匹配的病人</span>
          试试放宽条件，或者检查手机号是不是只输了后几位。
        </div>
      </div>
    </section>

    <section v-if="selected" class="section reveal">
      <PatientTimeline :patient-uuid="selected" />
    </section>
  </div>
</template>
