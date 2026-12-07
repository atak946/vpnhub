<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import { getVersion } from "@tauri-apps/api/app";
import { api, type AppSettings } from "../api";
import Icon from "./Icon.vue";
import { isWindows, text } from "../platform";

const emit = defineEmits<{ (e: "close"): void }>();

const settings = ref<AppSettings | null>(null);
const error = ref<string | null>(null);
const saving = ref(false);
const recording = ref(false);

/** macOS: "Alt+Super+V" -> "⌥⌘V"; Windows: "Control+Alt+V" -> "Ctrl+Alt+V" */
const shortcutLabel = computed(() => {
  const s = settings.value?.shortcut ?? "";
  if (!s) return "Kapalı";
  const keys = s.split("+");
  if (isWindows) {
    const win: Record<string, string> = { Control: "Ctrl", Super: "Win", CmdOrCtrl: "Ctrl" };
    return keys.map((k) => win[k] ?? k.replace(/^Key/, "")).join("+");
  }
  const mac: Record<string, string> = { Alt: "⌥", Super: "⌘", Control: "⌃", Shift: "⇧", CmdOrCtrl: "⌘" };
  return keys.map((k) => mac[k] ?? k.replace(/^Key/, "")).join("");
});

async function persist(patch: Partial<AppSettings>) {
  if (!settings.value) return;
  const next = { ...settings.value, ...patch };
  error.value = null;
  saving.value = true;
  try {
    await api.setSettings(next);
    settings.value = next;
  } catch (e) {
    error.value = String(e);
  } finally {
    saving.value = false;
  }
}

/** Kısayol kaydı: değiştirici + bir tuş basılınca biter */
function onRecordKey(e: KeyboardEvent) {
  if (!recording.value) return;
  e.preventDefault();
  e.stopPropagation();
  if (e.key === "Escape") {
    recording.value = false;
    return;
  }
  if (["Alt", "Meta", "Control", "Shift"].includes(e.key)) return;
  const mods = [e.ctrlKey && "Control", e.altKey && "Alt", e.shiftKey && "Shift", e.metaKey && "Super"].filter(Boolean);
  if (!mods.length) {
    error.value = "Kısayolda en az bir değiştirici tuş (⌘ ⌥ ⌃ ⇧) olmalı.";
    return;
  }
  const key = e.code.startsWith("Key") ? e.code.slice(3) : e.code.startsWith("Digit") ? e.code.slice(5) : e.code;
  recording.value = false;
  void persist({ shortcut: [...mods, key].join("+") });
}

function onKey(e: KeyboardEvent) {
  if (recording.value) return onRecordKey(e);
  if (e.key === "Escape") emit("close");
}

const version = ref("");
const updateState = ref<string | null>(null);
const checking = ref(false);

async function checkUpdate() {
  checking.value = true;
  updateState.value = null;
  try {
    const u = await api.checkUpdate();
    updateState.value = u ? `Yeni sürüm var: ${u.version}` : "Güncelsin.";
    if (u) await api.installUpdate();
  } catch (e) {
    updateState.value = String(e);
  } finally {
    checking.value = false;
  }
}

onMounted(async () => {
  version.value = await getVersion().catch(() => "");
  window.addEventListener("keydown", onKey, true);
  try {
    settings.value = await api.getSettings();
  } catch (e) {
    error.value = String(e);
  }
});
onUnmounted(() => window.removeEventListener("keydown", onKey, true));
</script>

<template>
  <div class="backdrop" @click.self="emit('close')">
    <section class="sheet settings" role="dialog" aria-modal="true" aria-label="Ayarlar">
      <header class="settings__head">
        <h2>Ayarlar</h2>
        <span v-if="saving" class="spinner settings__spin" />
        <button type="button" class="icon-btn" title="Kapat (Esc)" @click="emit('close')"><Icon name="x" :size="15" /></button>
      </header>

      <div v-if="settings" class="settings__body">
        <label class="row">
          <div>
            <strong>Oturum açılışında başlat</strong>
            <p>Bilgisayar açılınca VPN Hub {{ text.trayHere }} hazır olur.</p>
          </div>
          <input
            type="checkbox"
            class="switch"
            :checked="settings.launch_at_login"
            @change="persist({ launch_at_login: ($event.target as HTMLInputElement).checked })"
          />
        </label>

        <label class="row">
          <div>
            <strong>Kopunca yeniden bağlan</strong>
            <p>Bağlantı beklenmedik şekilde düşerse otomatik tekrar dener. Kod gerekirse panel açılır.</p>
          </div>
          <input
            type="checkbox"
            class="switch"
            :checked="settings.auto_reconnect"
            @change="persist({ auto_reconnect: ($event.target as HTMLInputElement).checked })"
          />
        </label>

        <label class="row">
          <div>
            <strong>Bildirimler</strong>
            <p>Bağlandı, bağlantı düştü ve yeniden bağlanma sonucu.</p>
          </div>
          <input
            type="checkbox"
            class="switch"
            :checked="settings.notifications"
            @change="persist({ notifications: ($event.target as HTMLInputElement).checked })"
          />
        </label>

        <div class="row">
          <div>
            <strong>Paneli açan kısayol</strong>
            <p>Her yerden {{ text.trayPanel }} açar.</p>
          </div>
          <div class="shortcut">
            <button type="button" class="shortcut__key" :class="{ 'is-recording': recording }" @click="recording = !recording">
              {{ recording ? "Tuşlara bas…" : shortcutLabel }}
            </button>
            <button v-if="settings.shortcut && !recording" type="button" class="icon-btn" title="Kısayolu kapat" @click="persist({ shortcut: '' })">
              <Icon name="x" :size="13" />
            </button>
          </div>
        </div>

        <div class="row">
          <div>
            <strong>Sürüm {{ version }}</strong>
            <p>{{ updateState ?? "Yeni sürümler GitHub'dan denetlenir; kurulum imza doğrulamasıyla yapılır." }}</p>
          </div>
          <button type="button" class="btn" :disabled="checking" @click="checkUpdate">
            <span v-if="checking" class="spinner" />
            Güncellemeleri denetle
          </button>
        </div>

        <p v-if="error" class="settings__error">{{ error }}</p>
      </div>
      <div v-else-if="!error" class="settings__loading"><span class="spinner" /></div>
      <p v-else class="settings__error settings__body">{{ error }}</p>
    </section>
  </div>
</template>

<style scoped>
.settings { width: min(460px, 100%); }
.settings__head { display: flex; align-items: center; gap: 10px; padding: 18px 16px 8px 20px; }
.settings__head h2 { flex: 1; font-size: 16px; font-weight: 600; }
.settings__spin { width: 12px; height: 12px; color: var(--text-muted); }
.settings__body { display: flex; flex-direction: column; padding: 4px 20px 18px; }
.settings__loading { display: grid; place-items: center; padding: 30px; color: var(--text-muted); }
.settings__error {
  margin-top: 10px;
  padding: 10px 12px;
  border-radius: 8px;
  font-size: 13px;
  color: var(--red);
  background: color-mix(in srgb, var(--red) 8%, transparent);
}

.row {
  display: flex;
  align-items: center;
  gap: 16px;
  padding: 13px 0;
  cursor: default;
}
.row + .row { border-top: 0.5px solid var(--border-subtle); }
.row > div:first-child { flex: 1; min-width: 0; }
.row strong { font-size: 14px; font-weight: 500; }
.row p { margin-top: 2px; font-size: 12.5px; line-height: 1.4; color: var(--text-muted); }

/* iOS tarzı anahtar */
.switch {
  appearance: none;
  position: relative;
  width: 38px;
  height: 22px;
  flex-shrink: 0;
  margin: 0;
  border-radius: 999px;
  background: var(--air-selected);
  cursor: pointer;
  transition: background-color 180ms var(--ease-out);
}
.switch::after {
  content: "";
  position: absolute;
  top: 2px;
  left: 2px;
  width: 18px;
  height: 18px;
  border-radius: 50%;
  background: #fff;
  box-shadow: 0 1px 3px rgba(15, 25, 45, 0.25);
  transition: transform 220ms var(--ease-spring);
}
.switch:checked { background: var(--green); }
.switch:checked::after { transform: translateX(16px); }
.switch:focus-visible { outline: none; box-shadow: 0 0 0 1.5px var(--accent), 0 0 0 5px var(--accent-glow); }

.shortcut { display: flex; align-items: center; gap: 2px; }
.shortcut__key {
  min-width: 92px;
  height: 32px;
  padding: 0 12px;
  border: none;
  border-radius: 8px;
  background: var(--air-field);
  color: var(--text-primary);
  font-family: var(--font-mono);
  font-size: 14px;
  letter-spacing: 0.08em;
  cursor: pointer;
  transition: background-color var(--dur-fast), box-shadow var(--dur-fast);
}
.shortcut__key:hover { background: var(--air-field-hover); }
.shortcut__key.is-recording {
  font-family: inherit;
  font-size: 12.5px;
  letter-spacing: 0;
  color: var(--accent);
  background: #fff;
  box-shadow: 0 0 0 1.5px var(--accent), 0 0 0 5px var(--accent-glow);
}
</style>
