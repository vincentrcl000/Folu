<script setup lang="ts">
/**
 * 独立弹窗（遮罩 + 对话框）。登记回访单与病历都用它。
 *
 * 关闭方式：右上角「关闭」、点遮罩、Esc。关闭不销毁外部状态 ——
 * 待回访列表的滚动位置由列表自己保存，弹窗开关不影响它。
 */
import { onMounted, onUnmounted } from "vue";

const props = defineProps<{ title: string; open: boolean; wide?: boolean }>();
const emit = defineEmits<{ close: [] }>();

function onKey(e: KeyboardEvent) {
  if (e.key === "Escape" && props.open) emit("close");
}

onMounted(() => window.addEventListener("keydown", onKey));
onUnmounted(() => window.removeEventListener("keydown", onKey));
</script>

<template>
  <Teleport to="body">
    <div v-if="open" class="modal-backdrop" @click.self="emit('close')">
      <div
        class="modal"
        :class="{ 'modal--wide': wide }"
        role="dialog"
        aria-modal="true"
        :aria-label="title"
      >
        <header class="modal-head">
          <h2 class="section-title">{{ title }}</h2>
          <button class="btn btn--ghost" @click="emit('close')">关闭 ✕</button>
        </header>
        <div class="modal-body">
          <slot />
        </div>
      </div>
    </div>
  </Teleport>
</template>
