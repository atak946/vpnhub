<script setup lang="ts">
import { nextTick, ref, watch } from "vue";
import { useVpn } from "../composables/useVpn";
import Icon from "./Icon.vue";

defineProps<{ open: boolean }>();
const emit = defineEmits<{ (e: "close"): void }>();

const STICK_THRESHOLD_PX = 40;

const { logs, clearLogs, showToast } = useVpn();
const box = ref<HTMLElement | null>(null);

function tone(text: string): string {
  if (/^E? ?[0-9a-f]{4}:\s/i.test(text.trim())) return "dim"; // hex dump
  if (/fail|error|denied|refused|reject|unable|cannot/i.test(text)) return "bad";
  if (/Configured as|Connected .* as .* using|ESP session established|Established/i.test(text)) return "good";
  return "";
}

// Kullanıcı yukarı kaydırmadıysa sona yapış
watch(
  () => logs.value.length,
  async () => {
    const el = box.value;
    const atBottom = !el || el.scrollHeight - el.scrollTop - el.clientHeight < STICK_THRESHOLD_PX;
    await nextTick();
    if (atBottom) box.value?.scrollTo({ top: box.value.scrollHeight });
  },
);

async function copyAll() {
  try {
    await navigator.clipboard.writeText(logs.value.map((l) => l.text).join("\n"));
    showToast("Log panoya kopyalandı.");
  } catch (e) {
    showToast(`Kopyalanamadı: ${String(e)}`);
  }
}
</script>

<template>
  <section class="drawer" :class="{ 'is-open': open }" :aria-hidden="!open">
    <header class="drawer__head">
      <span class="drawer__title">Log</span>
      <span class="muted drawer__count">{{ logs.length }} satır</span>
      <span class="drawer__spacer" />
      <button type="button" class="icon-btn" title="Kopyala" @click="copyAll"><Icon name="copy" :size="14" /></button>
      <button type="button" class="icon-btn" title="Temizle" @click="clearLogs"><Icon name="trash" :size="14" /></button>
      <button type="button" class="icon-btn" title="Kapat" @click="emit('close')"><Icon name="x" :size="15" /></button>
    </header>
    <div ref="box" class="drawer__box selectable">
      <p v-if="!logs.length" class="drawer__empty">Henüz log yok. Bağlandığında openconnect çıktısı burada görünür.</p>
      <div v-for="l in logs" :key="l.key" class="line" :data-source="l.source" :data-tone="tone(l.text)">{{ l.text }}</div>
    </div>
  </section>
</template>

<style scoped>
.drawer {
  position: fixed;
  left: 0;
  right: 0;
  bottom: 0;
  z-index: 30;
  display: flex;
  flex-direction: column;
  height: 44vh;
  border-radius: 14px 14px 0 0;
  background: var(--bg-surface);
  box-shadow: 0 -10px 30px rgba(20, 30, 55, 0.12), 0 0 0 0.5px var(--border-default);
  transform: translateY(102%);
  transition: transform 320ms var(--ease-out);
}
.drawer.is-open { transform: translateY(0); }
.drawer__head {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 8px 10px 8px 18px;
  border-bottom: 0.5px solid var(--border-default);
}
.drawer__title { font-weight: 600; }
.drawer__count { font-size: 12px; }
.drawer__spacer { flex: 1; }
.drawer__box {
  flex: 1;
  overflow: auto;
  padding: 10px 18px 16px;
  font-family: var(--font-mono);
  font-size: 11.5px;
  line-height: 1.6;
}
.drawer__empty { color: var(--text-muted); font-family: inherit; }
.line { white-space: pre-wrap; word-break: break-all; color: var(--text-secondary); }
.line[data-source="auth"] { color: #2b4f9e; }
.line[data-tone="dim"] { color: var(--text-muted); opacity: 0.6; }
.line[data-tone="bad"] { color: var(--red); }
.line[data-tone="good"] { color: #0b8a50; font-weight: 600; }
</style>
