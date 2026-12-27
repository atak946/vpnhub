<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow, LogicalSize } from "@tauri-apps/api/window";
import { api, protocolLabel, protocolTile } from "../api";
import { explainError } from "../composables/useConnectFlow";
import { formatBytes, useTunnelStats } from "../composables/useTunnelStats";
import { useVpn } from "../composables/useVpn";
import Icon, { type IconName } from "./Icon.vue";
import ProfilePicker from "./ProfilePicker.vue";
import PromptPane from "./PromptPane.vue";
import SshPanelSection from "./SshPanelSection.vue";
import { text } from "../platform";

const SELECTED_KEY = "vpnhub.panel.selected";
const PANEL_WIDTH = 356; // Rust tarafındaki PANEL_WIDTH ile aynı

const {
  profiles,
  status,
  env,
  canConnect,
  stateOf,
  duration,
  connect,
  disconnect,
  flow,
  start,
  reloadProfiles,
  refreshEnv,
  healthOf,
} = useVpn();

// Son seçilen profil; bağlanan profil aşağıdaki watch ile seçili olur. Bağlıyken başka
// profil seçilebilir ("Buna geçiş yap")
const picked = ref<string | null>(localStorage.getItem(SELECTED_KEY));
const activeId = computed(() =>
  status.value && ["connected", "connecting", "disconnecting"].includes(status.value.state) ? status.value.profile_id : null,
);
const profile = computed(() => {
  const list = profiles.value;
  const byId = (id: string | null | undefined) => list.find((p) => p.id === id);
  return byId(flow.session.value?.profileId) ?? byId(picked.value) ?? byId(activeId.value) ?? list[0] ?? null;
});
function pick(id: string) {
  picked.value = id;
  localStorage.setItem(SELECTED_KEY, id);
}

const pickerOpen = ref(false);
const switcher = ref<HTMLButtonElement | null>(null);
// Bağlantı akışı sürerken (soru bekleniyor olabilir) profil değiştirilemez
const canSwitch = computed(() => profiles.value.length > 1 && (!flow.session.value || flow.session.value.phase === "failed"));
function closePicker() {
  pickerOpen.value = false;
  switcher.value?.focus();
}
function choose(id: string) {
  if (flow.session.value?.phase === "failed") flow.close();
  pick(id);
  closePicker();
}
watch(canSwitch, (ok) => {
  if (!ok) pickerOpen.value = false;
});

const state = computed(() => (profile.value ? stateOf(profile.value) : "idle"));
const connected = computed(() => state.value === "connected");
const busy = computed(() => ["authenticating", "connecting", "disconnecting"].includes(state.value));
const otherConnected = computed(() => !!activeId.value && activeId.value !== profile.value?.id);
const tile = computed(() => protocolTile(profile.value?.protocol ?? ""));
const session = computed(() => (flow.session.value?.profileId === profile.value?.id ? flow.session.value : null));
const currentStep = computed(() => {
  const steps = session.value?.steps ?? [];
  return steps.find((s) => !s.done) ?? steps[steps.length - 1] ?? null;
});

const stateText = computed(() => {
  if (!status.value) return text.tunnelNotReady;
  switch (state.value) {
    case "connected":
      return "Bağlı";
    case "authenticating":
      return session.value?.prompt ? "Cevabını bekliyor" : "Kimlik doğrulanıyor…";
    case "connecting":
      return "Tünel kuruluyor…";
    case "disconnecting":
      return "Kopuyor…";
    case "failed":
      return "Son deneme başarısız";
    default:
      return "Bağlı değil";
  }
});

const { stats, rxRate, txRate } = useTunnelStats(connected);
const health = computed(() => (profile.value ? healthOf(profile.value) : null));
const healthText = computed(() => {
  if (!connected.value) return DASH;
  const h = health.value;
  if (!h) return "kontrol ediliyor…";
  return h.ok ? `${h.latency_ms?.toFixed(0) ?? "?"} ms` : "yanıt yok";
});
const healthTone = computed(() => (!connected.value || !health.value ? undefined : health.value.ok ? "ok" : "bad"));
const DASH = "—";
const rows = computed<{ icon: IconName; label: string; value: string; mono?: boolean; tone?: string }[]>(() => [
  { icon: "server", label: "Sunucu", value: profile.value?.server ?? DASH, mono: true },
  { icon: "globe", label: "VPN IP", value: connected.value ? stats.value?.ip ?? "…" : DASH, mono: true },
  { icon: "clock", label: "Süre", value: connected.value ? duration(status.value?.connected_since ?? null) : DASH },
  {
    icon: "download",
    label: "İndirme",
    value: connected.value && stats.value ? `${formatBytes(stats.value.rx_bytes)} · ${formatBytes(rxRate.value)}/s` : DASH,
  },
  {
    icon: "upload",
    label: "Yükleme",
    value: connected.value && stats.value ? `${formatBytes(stats.value.tx_bytes)} · ${formatBytes(txRate.value)}/s` : DASH,
  },
  { icon: "user", label: "Kullanıcı", value: profile.value?.username || DASH },
  ...(profile.value?.health_host
    ? [{ icon: "activity" as IconName, label: "İç ağ", value: healthText.value, tone: healthTone.value }]
    : []),
]);

function onPrimary() {
  if (!profile.value) return;
  if (connected.value || state.value === "connecting") return void disconnect();
  void connect(profile.value);
}

// Pencere yüksekliğini içeriğe uydur (şeffaf boşluk tıklamaları yutmasın)
const root = ref<HTMLElement | null>(null);
let observer: ResizeObserver | undefined;
let stopVpn: (() => void) | undefined;
let unlisten: UnlistenFn | undefined;

onMounted(async () => {
  stopVpn = await start();
  observer = new ResizeObserver(([entry]) => {
    const h = Math.ceil(entry.target.getBoundingClientRect().height);
    void getCurrentWindow().setSize(new LogicalSize(PANEL_WIDTH, h));
  });
  if (root.value) observer.observe(root.value);
  // Ana pencerede yapılan değişiklikler (profil ekleme vb.) panel açılınca yansısın
  unlisten = await listen("panel-shown", () => {
    pickerOpen.value = false;
    if (activeId.value) pick(activeId.value);
    void reloadProfiles();
    void refreshEnv();
  });
});
onUnmounted(() => {
  observer?.disconnect();
  unlisten?.();
  stopVpn?.();
});

// Başarıyla bağlanınca akış kartı kendiliğinden kapanır; seçimi bağlanan profile sabitle
watch(activeId, (id) => id && pick(id), { immediate: true });
</script>

<template>
  <div ref="root" class="wrap">
    <section class="panel" :data-state="state">
      <header>
        <h1 class="head__title">
          <button
            ref="switcher"
            type="button"
            class="head"
            :disabled="!canSwitch"
            :aria-expanded="canSwitch ? pickerOpen : undefined"
            :title="canSwitch ? 'Profil değiştir' : undefined"
            @click="pickerOpen = !pickerOpen"
          >
            <span class="tile head__tile" :style="{ background: tile.color }">
              {{ tile.short }}
              <span class="head__dot" :data-state="state" />
            </span>
            <span class="head__text">
              <span class="head__name">{{ profile?.name ?? "VPN Hub" }}</span>
              <span class="head__state" :data-state="state">
                <span v-if="busy" class="spinner head__spin" />
                {{ profile ? stateText : "Henüz profil yok" }}
              </span>
            </span>
            <span v-if="profile" class="head__proto">{{ protocolLabel(profile.protocol).split(" ")[0] }}</span>
            <Icon v-if="canSwitch" name="chevronDown" :size="16" class="head__chevron" />
          </button>
        </h1>
      </header>

      <div v-if="profile" class="body">
        <ProfilePicker
          v-if="pickerOpen"
          :profiles="profiles"
          :selected-id="profile.id"
          @pick="choose"
          @close="closePicker"
        />
        <div class="body__main" :inert="pickerOpen">
          <button
            v-if="!session || session.phase === 'connected'"
            type="button"
            class="btn primary"
            :class="connected || state === 'connecting' ? 'btn--danger' : 'btn--primary'"
            :disabled="state === 'disconnecting' || (!connected && state !== 'connecting' && !canConnect)"
            @click="onPrimary"
          >
            <span v-if="state === 'disconnecting'" class="spinner" />
            {{ connected || state === "connecting" ? "Bağlantıyı kes" : otherConnected ? "Buna geçiş yap" : "Bağlan" }}
          </button>

          <div v-else class="flow">
            <div v-if="session.phase !== 'failed'" class="flow__step">
              <span class="spinner" />
              <span>{{ currentStep?.label ?? "Bağlanıyor…" }}</span>
              <span v-if="currentStep?.detail" class="flow__detail mono">{{ currentStep.detail }}</span>
              <button type="button" class="btn btn--quiet flow__cancel" @click="flow.cancel()">İptal</button>
            </div>
            <PromptPane
              v-if="session.prompt"
              :key="session.prompt.text"
              :prompt="session.prompt"
              @answer="(v, d) => flow.answer(v, d)"
            />
            <div v-if="session.phase === 'failed'" class="flow__error">
              <strong>{{ explainError(session.error ?? "") }}</strong>
              <p class="mono selectable">{{ session.error }}</p>
              <div class="flow__actions">
                <button type="button" class="btn btn--quiet" @click="api.showMain('log')">Log</button>
                <button type="button" class="btn" @click="flow.close()">Kapat</button>
                <button type="button" class="btn btn--primary" @click="connect(profile)">Tekrar dene</button>
              </div>
            </div>
          </div>

          <p v-if="env && env.extension !== 'enabled'" class="warn">
            {{ text.tunnelDisabled }}
          </p>

          <dl class="info" :data-on="connected">
            <div v-for="r in rows" :key="r.label" class="info__row">
              <dt><Icon :name="r.icon" :size="15" /> {{ r.label }}</dt>
              <dd :class="{ mono: r.mono }" :data-tone="r.tone" :title="r.value">{{ r.value }}</dd>
            </div>
          </dl>
        </div>
      </div>

      <SshPanelSection />

      <footer class="foot">
        <button type="button" class="foot__open" @click="api.showMain()">
          <Icon name="external" :size="14" /> VPN Hub'ı aç
        </button>
        <span class="foot__spacer" />
        <button
          v-if="profile"
          type="button"
          class="icon-btn"
          title="Profili düzenle"
          @click="api.showMain(`edit:${profile.id}`)"
        >
          <Icon name="pencil" :size="15" />
        </button>
        <button type="button" class="icon-btn" title="Log" @click="api.showMain('log')"><Icon name="terminal" :size="15" /></button>
        <button type="button" class="icon-btn foot__quit" title="Çıkış (bağlantıyı kapatır)" @click="api.quitApp()">
          <Icon name="power" :size="15" />
        </button>
      </footer>
    </section>
  </div>
</template>

<style scoped>
.wrap { padding: 8px; }
.panel {
  display: flex;
  flex-direction: column;
  gap: 14px;
  padding: 16px;
  border-radius: 14px;
  background: var(--bg-secondary);
  box-shadow: 0 10px 28px rgba(20, 30, 55, 0.2), 0 2px 6px rgba(20, 30, 55, 0.08), 0 0 0 0.5px var(--border-default);
  animation: sheet-pop 240ms var(--ease-spring);
  transform-origin: top center;
}

.head__title { margin: 0; font: inherit; }
.head {
  display: flex;
  align-items: center;
  gap: 12px;
  width: calc(100% + 16px);
  margin: -8px;
  padding: 8px;
  border: none;
  border-radius: 12px;
  background: transparent;
  color: var(--text-primary);
  font: inherit;
  text-align: left;
  cursor: pointer;
  transition: background-color var(--dur-fast);
}
.head:disabled { cursor: default; }
.head:hover:not(:disabled) { background: var(--hover); }
.head:active:not(:disabled) { background: var(--pressed); }
.head:focus-visible { outline: 1.5px solid var(--accent); outline-offset: -1.5px; }
.head__chevron { flex-shrink: 0; color: var(--text-muted); transition: transform var(--dur-fast) var(--ease-out); }
.head[aria-expanded="true"] .head__chevron { transform: rotate(180deg); }
.head__tile { width: 44px; height: 44px; border-radius: 12px; font-size: 14px; }
.head__dot {
  position: absolute;
  right: -2px;
  bottom: -2px;
  width: 12px;
  height: 12px;
  border-radius: 50%;
  background: color-mix(in srgb, var(--text-muted) 55%, var(--bg-secondary));
  box-shadow: 0 0 0 2px var(--bg-secondary);
}
.head__dot[data-state="connected"] { background: var(--green); box-shadow: 0 0 0 2px var(--bg-secondary), 0 0 0 4px color-mix(in srgb, var(--green) 40%, transparent); }
.head__dot[data-state="authenticating"],
.head__dot[data-state="connecting"],
.head__dot[data-state="disconnecting"] { background: var(--yellow); animation: pulse-dot 1.4s ease-in-out infinite; }
.head__dot[data-state="failed"] { background: var(--red); }
.head__text { display: flex; flex: 1; flex-direction: column; min-width: 0; }
.head__name { overflow: hidden; white-space: nowrap; text-overflow: ellipsis; font-size: 17px; font-weight: 650; letter-spacing: -0.015em; }
.head__state { display: flex; align-items: center; gap: 6px; margin-top: 2px; font-size: 13px; color: var(--text-secondary); }
.head__state[data-state="connected"] { color: #0b8a50; font-weight: 500; }
.head__state[data-state="failed"] { color: var(--red); }
.head__spin { width: 11px; height: 11px; border-width: 1.5px; }
.head__proto {
  padding: 3px 8px;
  border-radius: 6px;
  font-size: 11px;
  font-weight: 600;
  color: var(--text-secondary);
  background: var(--air-field);
}

/* Profil listesi gövdenin üstünü kaplar: panel boyu, dolayısıyla konumu değişmez */
.body { position: relative; }
.body__main { display: flex; flex-direction: column; gap: 14px; }

.primary { width: 100%; min-height: 46px; border-radius: 11px; font-size: 15px; font-weight: 600; }

.flow { display: flex; flex-direction: column; gap: 10px; }
.flow__step {
  display: flex;
  align-items: center;
  gap: 9px;
  min-height: 46px;
  padding: 0 6px 0 14px;
  border-radius: 11px;
  font-weight: 600;
  color: #9a6a00;
  background: color-mix(in srgb, var(--yellow) 12%, transparent);
}
.flow__detail {
  overflow: hidden;
  padding: 2px 7px;
  border-radius: 6px;
  font-size: 11px;
  font-weight: 400;
  color: var(--text-secondary);
  background: rgba(255, 255, 255, 0.6);
  white-space: nowrap;
  text-overflow: ellipsis;
}
.flow__cancel { margin-left: auto; min-height: 30px; padding: 0 10px; }
.flow__error {
  padding: 12px 14px;
  border-radius: 11px;
  background: color-mix(in srgb, var(--red) 8%, transparent);
}
.flow__error strong { display: block; font-size: 13.5px; line-height: 1.4; }
.flow__error p { margin-top: 5px; font-size: 11px; color: var(--text-secondary); word-break: break-word; }
.flow__actions { display: flex; justify-content: flex-end; gap: 6px; margin-top: 10px; }

.warn { font-size: 12.5px; color: #9a6a00; }

.info {
  display: flex;
  flex-direction: column;
  margin: 0;
  padding: 4px 14px;
  border-radius: 12px;
  background: var(--bg-surface);
  box-shadow: var(--shadow-card);
}
.info__row { display: flex; align-items: center; justify-content: space-between; gap: 12px; min-height: 36px; }
.info__row + .info__row { border-top: 0.5px solid var(--border-subtle); }
.info dt { display: flex; align-items: center; gap: 10px; font-size: 13.5px; color: var(--text-secondary); }
.info dt svg { color: var(--text-muted); }
.info dd {
  min-width: 0;
  margin: 0;
  overflow: hidden;
  font-size: 13.5px;
  font-weight: 500;
  color: var(--text-primary);
  white-space: nowrap;
  text-overflow: ellipsis;
}
.info dd.mono { font-size: 12.5px; }
.info dd[data-tone="ok"] { color: #0b8a50; }
.info dd[data-tone="bad"] { color: var(--red); }
.info[data-on="true"] dt svg { color: var(--accent); }

.foot { display: flex; align-items: center; gap: 2px; padding-top: 10px; border-top: 0.5px solid var(--border-default); }
.foot__open {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  height: 30px;
  padding: 0 8px;
  border: none;
  border-radius: 8px;
  background: transparent;
  color: var(--text-secondary);
  font: inherit;
  font-size: 13px;
  font-weight: 500;
  cursor: pointer;
}
.foot__open:hover { background: var(--hover); color: var(--text-primary); }
.foot__spacer { flex: 1; }
.foot__quit:hover { color: var(--red); }
</style>
