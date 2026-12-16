<script setup lang="ts">
import { onMounted, ref } from "vue";
import { open } from "@tauri-apps/plugin-dialog";
import { api, parseError, type ImportPreview, type ImportResult } from "../api";

const emit = defineEmits<{ changed: [] }>();

const filePath = ref("");
const preview = ref<ImportPreview | null>(null);
const result = ref<ImportResult | null>(null);
const error = ref("");
const busy = ref(false);
const policy = ref("skip");
/** 默认回访模板：表里没有「回访模板名」列时（真表就没有）用它补上。空 = 不生成任务。 */
const template = ref("");
const templates = ref<[string, string][]>([]);

const POLICY_LABEL: Record<string, string> = {
  skip: "跳过（保留库中原值）",
  overwrite: "覆盖（用文件的值改写库）",
  "create-new": "另建（同类型同日再建一条就诊）",
};

onMounted(async () => {
  try {
    templates.value = await api.templates();
  } catch {
    templates.value = [];
  }
});

async function pick() {
  error.value = "";
  try {
    const picked = await open({
      multiple: false,
      filters: [{ name: "名单", extensions: ["xlsx", "xls", "csv"] }],
    });
    if (typeof picked === "string") {
      filePath.value = picked;
      preview.value = null;
      result.value = null;
      await runPreview();
    }
  } catch (e) {
    error.value = parseError(e).message;
  }
}

async function runPreview() {
  if (!filePath.value) return;
  busy.value = true;
  error.value = "";
  result.value = null;
  try {
    preview.value = await api.importPreview(filePath.value, template.value || null);
  } catch (e) {
    error.value = parseError(e).message;
    preview.value = null;
  } finally {
    busy.value = false;
  }
}

async function runCommit() {
  if (!filePath.value) return;
  busy.value = true;
  error.value = "";
  try {
    result.value = await api.importCommit(filePath.value, policy.value, template.value || null);
    preview.value = null;
    emit("changed");
  } catch (e) {
    error.value = parseError(e).message;
  } finally {
    busy.value = false;
  }
}

/** 冲突未决策时提交会被后端拒绝 —— 界面先把按钮禁掉，省一次往返。 */
function canCommit(): boolean {
  if (!preview.value) return false;
  if (preview.value.conflicts > 0 && policy.value === "") return false;
  return preview.value.valid > 0 || preview.value.conflicts > 0;
}

function downloadReceipt() {
  if (!result.value) return;
  const blob = new Blob(["\ufeff", result.value.receipt_csv], {
    type: "text/csv;charset=utf-8",
  });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = "导入回执.csv";
  a.click();
  URL.revokeObjectURL(url);
}
</script>

<template>
  <div>
    <header class="page-head">
      <div>
        <h1 class="page-title">导入名单</h1>
        <p class="page-note">
          支持 xlsx / xls / csv。表头按别名识别（「手机」「联系电话」都认），列顺序无所谓。
          脏数据先规范化再校验 —— 带空格的手机号不会被误判成格式错误。
        </p>
      </div>
      <button class="btn btn--primary" :disabled="busy" @click="pick">选择文件…</button>
    </header>

    <div v-if="error" class="notice notice--alarm">{{ error }}</div>

    <div class="sheet" style="padding: 14px 16px; margin-bottom: 18px">
      <label class="field" style="max-width: 340px">
        <span class="field-label">默认回访模板（表里没有「回访模板名」列时用；不选则只建就诊、不生成任务）</span>
        <select v-model="template" class="select" @change="runPreview">
          <option value="">不生成任务</option>
          <option v-for="[uuid, name] in templates" :key="uuid" :value="name">{{ name }}</option>
        </select>
      </label>
    </div>

    <div v-if="filePath" class="notice">
      <span class="num">{{ filePath }}</span>
      <button class="btn btn--ghost" :disabled="busy" @click="runPreview">重新预检</button>
    </div>

    <!-- 预检结果 -->
    <section v-if="preview" class="section reveal">
      <div class="stat-row" style="margin-bottom: 18px">
        <div class="stat" style="cursor: default">
          <span class="stat-label">总行数</span>
          <span class="stat-value">{{ preview.total }}</span>
        </div>
        <div class="stat" style="cursor: default">
          <span class="stat-label">合法行</span>
          <span class="stat-value" style="color: var(--ok)">{{ preview.valid }}</span>
        </div>
        <div class="stat" :class="{ 'stat--alarm': preview.errors > 0 }" style="cursor: default">
          <span class="stat-label">错误行</span>
          <span class="stat-value">{{ preview.errors }}</span>
        </div>
        <div class="stat" :class="{ 'stat--alarm': preview.conflicts > 0 }" style="cursor: default">
          <span class="stat-label">冲突行</span>
          <span class="stat-value">{{ preview.conflicts }}</span>
        </div>
      </div>

      <!-- 冲突决策 -->
      <div v-if="preview.conflicts > 0" class="sheet" style="padding: 16px 18px; margin-bottom: 20px">
        <div class="section-head">
          <h2 class="section-title">冲突需要逐条决策</h2>
          <div class="section-rule" />
        </div>
        <p class="page-note" style="margin-bottom: 12px">
          以下 {{ preview.conflicts }} 行的病人在同一天同一就诊类型下已有记录。
          <strong>不静默跳过，也不默认覆盖</strong> —— 请选一种处理方式。
        </p>
        <div class="field" style="max-width: 340px">
          <span class="field-label">处理方式</span>
          <select v-model="policy" class="select">
            <option v-for="(label, key) in POLICY_LABEL" :key="key" :value="key">
              {{ label }}
            </option>
          </select>
        </div>
        <p class="page-note" style="margin-top: 10px">
          冲突行号：<span class="num">{{ preview.conflict_lines.join("、") }}</span>
        </p>
      </div>

      <!-- 错误明细 -->
      <div v-if="preview.error_lines.length" class="sheet" style="overflow: hidden">
        <table class="ledger">
          <thead>
            <tr>
              <th style="width: 72px">行号</th>
              <th style="width: 110px">列</th>
              <th>原始值</th>
              <th>原因</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="(e, i) in preview.error_lines.slice(0, 200)" :key="i">
              <td class="num cell-days" style="color: var(--ink-soft)">{{ e.line }}</td>
              <td class="cell-muted">{{ e.column ?? "（整行）" }}</td>
              <td class="num">{{ e.raw_value || "—" }}</td>
              <td>{{ e.reason }}</td>
            </tr>
          </tbody>
        </table>
      </div>
      <p v-if="preview.error_lines.length > 200" class="page-note" style="margin-top: 8px">
        只显示前 200 条；全部 {{ preview.error_lines.length }} 条在提交后的回执里。
      </p>

      <div class="btn-row" style="margin-top: 18px">
        <button class="btn btn--primary" :disabled="busy || !canCommit()" @click="runCommit">
          {{ busy ? "写入中…" : "确认导入" }}
        </button>
        <span class="page-note" style="margin: 0">
          合法行在一次事务里写入；任何一行写入失败只回退该行，不会拖累整批；
          进程被杀则整批回滚，不留半条。
        </span>
      </div>
    </section>

    <!-- 导入结果 -->
    <section v-if="result" class="section reveal">
      <div class="notice notice--ok">
        <strong>导入完成</strong>：共 {{ result.total }} 行，写入 <span class="num">{{ result.written }}</span> 行，
        错误 <span class="num">{{ result.errors }}</span> 条，
        冲突 <span class="num">{{ result.conflicts }}</span> 条。
      </div>
      <div v-if="result.receipt_csv.trim()" class="btn-row">
        <button class="btn" @click="downloadReceipt">下载错误回执（CSV）</button>
      </div>
    </section>

    <div v-if="!filePath && !preview" class="sheet">
      <div class="empty">
        <span class="empty-mark">还没有选择文件</span>
        点右上角「选择文件…」挑一份名单。Excel 的第一张工作表会被读取，
        表头行可以在前 10 行内的任意位置。
      </div>
    </div>
  </div>
</template>
