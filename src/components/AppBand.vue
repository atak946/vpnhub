<script setup lang="ts">
import { computed } from "vue";
import { useVpn } from "../composables/useVpn";
import Icon from "./Icon.vue";
import { isMac, isWindows } from "../platform";

defineProps<{ logOpen: boolean }>();
const emit = defineEmits<{ (e: "toggle-log"): void; (e: "add"): void; (e: "settings"): void }>();

const { status, duration, flow } = useVpn();

const summary = computed(() => {
  const s = status.value;
  if (!s) return { tone: "off", text: isWindows ? "Hizmet çalışmıyor" : "Uzantı hazır değil" };
  if (s.state === "connected") {
    const since = duration(s.connected_since);
    return { tone: "on", text: [s.profile_name ?? "VPN", since].filter(Boolean).join(" · ") };
  }
  if (s.state === "connecting" || flow.session.value) return { tone: "busy", text: "Bağlanıyor…" };
  if (s.state === "disconnecting") return { tone: "busy", text: "Kopuyor…" };
  return { tone: "idle", text: "Bağlı değil" };
});
</script>

<template>
  <header class="band" :data-platform="isMac ? 'mac' : 'other'" data-tauri-drag-region>
    <h1 class="band__title" data-tauri-drag-region>VPN Hub</h1>
    <button
      v-if="flow.session.value && !flow.session.value.visible"
      type="button"
      class="band__chip band__chip--action"
      :data-tone="summary.tone"
      title="Bağlantı penceresini göster"
      @click="flow.setVisible(true)"
    >
      <span class="band__dot" />
      {{ summary.text }} · Göster
    </button>
    <span v-else class="band__chip" :data-tone="summary.tone" data-tauri-drag-region>
      <span class="band__dot" />
      {{ summary.text }}
    </span>
    <div class="band__spacer" data-tauri-drag-region />
    <button type="button" class="band__icon" title="Ayarlar" @click="emit('settings')">
      <Icon name="settings" :size="15" />
    </button>
    <button type="button" class="band__icon" :aria-pressed="logOpen" title="Log" @click="emit('toggle-log')">
      <Icon name="terminal" :size="15" />
    </button>
    <button type="button" class="band__pill" @click="emit('add')">
      <Icon name="plus" :size="14" />
      Profil
    </button>
  </header>
</template>

<style scoped>
.band {
  --fg: #fff;
  --fg-2: rgba(255, 255, 255, 0.74);
  --fg-3: rgba(255, 255, 255, 0.52);
  display: flex;
  align-items: center;
  gap: 10px;
  height: 52px;
  padding: 0 12px 0 18px;
  flex-shrink: 0;
  background: var(--air-strip);
  color: var(--fg);
}
/* macOS: başlık çubuğu gizli, pencere butonları bandın içinde */
.band[data-platform="mac"] { padding-left: 88px; }
.band__title { font-size: 14px; font-weight: 600; letter-spacing: -0.01em; }
.band__chip {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  height: 26px;
  padding: 0 11px;
  border-radius: 999px;
  font-size: 12.5px;
  font-weight: 500;
  color: var(--fg-2);
  background: rgba(0, 0, 0, 0.18);
}
.band__chip--action { border: none; font: inherit; font-size: 12.5px; font-weight: 500; cursor: pointer; }
.band__chip--action:hover { color: var(--fg); background: rgba(0, 0, 0, 0.28); }
.band__dot { width: 7px; height: 7px; border-radius: 50%; background: var(--fg-3); }
.band__chip[data-tone="on"] { color: var(--fg); }
.band__chip[data-tone="on"] .band__dot { background: var(--green); box-shadow: 0 0 0 3px rgba(18, 183, 106, 0.25); }
.band__chip[data-tone="busy"] .band__dot { background: var(--yellow); animation: pulse-dot 1.4s ease-in-out infinite; }
.band__chip[data-tone="off"] .band__dot { background: var(--red); }
.band__spacer { flex: 1; align-self: stretch; }

.band__icon,
.band__pill {
  position: relative;
  isolation: isolate;
  border: none;
  background: transparent;
  font: inherit;
  cursor: pointer;
}
.band__icon::before,
.band__pill::before {
  content: "";
  position: absolute;
  inset: 0;
  z-index: -1;
  border-radius: inherit;
  background: rgba(255, 255, 255, 0.08);
  opacity: 0;
  transition: opacity var(--dur-fast) var(--ease-out);
}
.band__icon:hover::before,
.band__pill:hover::before { opacity: 1; }
.band__icon[aria-pressed="true"]::before { background: rgba(255, 255, 255, 0.15); opacity: 1; }
.band__icon:focus-visible,
.band__pill:focus-visible { outline: 1.5px solid rgba(255, 255, 255, 0.55); outline-offset: 1px; }

.band__icon {
  display: inline-grid;
  place-items: center;
  width: 32px;
  height: 32px;
  border-radius: 8px;
  color: var(--fg-3);
}
.band__icon:hover,
.band__icon[aria-pressed="true"] { color: var(--fg); }

.band__pill {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 32px;
  padding: 0 13px;
  border-radius: 9px;
  font-size: 13px;
  font-weight: 500;
  color: var(--fg);
  background: rgba(255, 255, 255, 0.1);
}
</style>
