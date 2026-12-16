<script setup lang="ts">
import { onMounted, ref } from "vue";
import { open, save } from "@tauri-apps/plugin-dialog";
import { api, parseError, type Counts } from "../api";

const emit = defineEmits<{ changed: [] }>();

const counts = ref<Counts | null>(null);
const dataDir = ref("");
const passphrase = ref("");
const error = ref("");
const notice = ref("");
const busy = ref(false);
const confirmText = ref("");

const TABLE_LABEL: Record<string, string> = {
  patient: "患者",
  visit: "就诊",
  template: "模板",
  template_node: "模板节点",
  task: "任务",
  record: "回访记录",
  task_reschedule: "改期记录",
  local_reminder_state: "本机提醒状态",
};

async function load() {
  try {
    const [c, d] = await Promise.all([api.counts(), api.dataLocation()]);
    counts.value = c;
    dataDir.value = d;
  } catch (e) {
    error.value = parseError(e).message;
  }
}

async function backup() {
  error.value = "";
  notice.value = "";
  if (!passphrase.value.trim()) {
    error.value = "备份口令不能为空 —— 否则备份里会出现明文姓名。";
    return;
  }
  busy.value = true;
  try {
    const out = await save({
      defaultPath: "folu-backup.fbk",
      filters: [{ name: "Folu 备份", extensions: ["fbk"] }],
    });
    if (!out) {
      busy.value = false;
      return;
    }
    const info = await api.createBackup(out, passphrase.value);
    notice.value = `已备份（schema v${info.schema_version}）→ ${info.path}`;
  } catch (e) {
    error.value = parseError(e).message;
  } finally {
    busy.value = false;
  }
}

async function restore() {
  error.value = "";
  notice.value = "";
  if (!passphrase.value.trim()) {
    error.value = "还原需要备份时的口令。";
    return;
  }
  busy.value = true;
  try {
    const from = await open({
      multiple: false,
      filters: [{ name: "Folu 备份", extensions: ["fbk"] }],
    });
    if (typeof from !== "string") {
      busy.value = false;
      return;
    }
    const v = await api.restoreBackup(from, passphrase.value);
    notice.value = `已还原到 schema v${v}。建议重启应用。`;
    await load();
    emit("changed");
  } catch (e) {
    error.value = parseError(e).message;
  } finally {
    busy.value = false;
  }
}

async function clearAll() {
  error.value = "";
  notice.value = "";
  if (confirmText.value !== "清空") {
    error.value = '为防止误操作，请在文本框里输入「清空」两个字。';
    return;
  }
  busy.value = true;
  try {
    await api.clearData(true);
    notice.value = "已清空全部数据。";
    confirmText.value = "";
    await load();
    emit("changed");
  } catch (e) {
    error.value = parseError(e).message;
  } finally {
    busy.value = false;
  }
}

onMounted(load);
</script>

<template>
  <div>
    <header class="page-head">
      <div>
        <h1 class="page-title">数据与设置</h1>
        <p class="page-note">
          数据只在本机。备份是加密的单文件，不知道口令读不出患者姓名；文件被改动任意一个字节都无法还原。
        </p>
      </div>
    </header>

    <div v-if="error" class="notice notice--alarm">{{ error }}</div>
    <div v-if="notice" class="notice notice--ok">{{ notice }}</div>

    <section v-if="counts" class="section reveal">
      <div class="section-head">
        <h2 class="section-title">本机数据</h2>
        <div class="section-rule" />
      </div>
      <div class="sheet" style="overflow: hidden">
        <table class="ledger">
          <thead>
            <tr>
              <th>表</th>
              <th style="width: 140px">行数</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="(label, key) in TABLE_LABEL" :key="key">
              <td :class="key === 'local_reminder_state' ? 'cell-muted' : 'cell-name'">
                {{ label }}
              </td>
              <td class="num">{{ counts[key as keyof Counts] }}</td>
            </tr>
          </tbody>
        </table>
      </div>
      <p class="page-note" style="margin-top: 10px">
        库文件位置：<span class="num">{{ dataDir }}</span>
      </p>
    </section>

    <section class="section reveal">
      <div class="section-head">
        <h2 class="section-title">备份与还原</h2>
        <div class="section-rule" />
      </div>
      <div class="sheet" style="padding: 16px 18px">
        <label class="field" style="max-width: 340px; margin-bottom: 14px">
          <span class="field-label">备份口令（还原时须一致）</span>
          <input v-model="passphrase" type="password" class="input" placeholder="自己记得住的一句" />
        </label>
        <div class="btn-row">
          <button class="btn btn--primary" :disabled="busy" @click="backup">备份到文件…</button>
          <button class="btn" :disabled="busy" @click="restore">从备份还原…</button>
        </div>
        <p class="page-note" style="margin-top: 12px">
          口令丢失等于备份丢失 —— 没有找回途径，这是加密的代价，不是缺陷。
        </p>
      </div>
    </section>

    <section class="section reveal">
      <div class="section-head">
        <h2 class="section-title">清空全部数据</h2>
        <div class="section-rule" />
      </div>
      <div class="sheet" style="padding: 16px 18px">
        <div class="notice notice--alarm">
          这会删掉所有患者、就诊、任务与回访记录，且<strong>不可撤销</strong>。请先备份。
        </div>
        <div class="form-grid" style="align-items: end">
          <label class="field">
            <span class="field-label">输入「清空」以确认</span>
            <input v-model="confirmText" class="input" placeholder="清空" />
          </label>
          <button class="btn btn--danger" :disabled="busy" @click="clearAll">确认清空</button>
        </div>
      </div>
    </section>
  </div>
</template>
