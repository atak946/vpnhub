import { computed, ref } from "vue";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { api, type AuthState, type Environment, type Health, type Profile, type Prompt, type Status } from "../api";
import { useConnectFlow } from "./useConnectFlow";

export type LogEntry = { key: string; text: string; source: "tunnel" | "auth" };

const MAX_LOGS = 1500;
const TOAST_MS = 6000;

// Uygulama tek pencereli: durum modül seviyesinde paylaşılıyor.
const profiles = ref<Profile[]>([]);
const status = ref<Status | null>(null);
const env = ref<Environment | null>(null);
const auth = ref<AuthState | null>(null);
const logs = ref<LogEntry[]>([]);
const toast = ref<string | null>(null);
const health = ref<Health | null>(null);
const now = ref(Date.now());

let lastSeq = 0;
/** Uzantı her yeni tünelde log sırasını sıfırlar; anahtarlar çakışmasın diye dönem sayacı */
let logEpoch = 0;
let authSeq = 0;
let started = false;

const tunnelReady = computed(() => env.value?.extension === "enabled");
const canConnect = computed(() => tunnelReady.value && !!env.value?.openconnect && !auth.value);

export type CardState = "idle" | "authenticating" | "connecting" | "connected" | "disconnecting" | "failed";

function stateOf(p: Profile): CardState {
  if (auth.value?.profile_id === p.id) {
    if (auth.value.phase === "authenticating") return "authenticating";
    if (auth.value.phase === "connecting") return "connecting";
  }
  if (status.value?.profile_id === p.id) return status.value.state;
  return "idle";
}

function duration(since: number | null): string {
  if (!since) return "";
  const s = Math.max(0, Math.floor(now.value / 1000 - since));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = s % 60;
  if (h) return `${h}sa ${m}dk`;
  return m ? `${m}dk ${sec}sn` : `${sec}sn`;
}

function showToast(msg: string) {
  toast.value = msg;
  setTimeout(() => {
    if (toast.value === msg) toast.value = null;
  }, TOAST_MS);
}

function pushLog(entry: LogEntry) {
  const next = [...logs.value, entry];
  logs.value = next.length > MAX_LOGS ? next.slice(next.length - MAX_LOGS) : next;
}

async function pullTunnelLogs() {
  try {
    const lines = await api.getLogs(lastSeq);
    for (const l of lines) {
      lastSeq = Math.max(lastSeq, l.seq);
      pushLog({ key: `t${logEpoch}-${l.seq}`, text: l.text, source: "tunnel" });
    }
  } catch {
    // Tünel kapalıyken uzantı log vermez; sessizce geç
  }
}

async function refreshEnv() {
  env.value = await api.environment();
}

async function reloadProfiles() {
  profiles.value = await api.listProfiles();
}

const flow = useConnectFlow({ status, profiles, reloadProfiles });

async function connect(p: Profile) {
  flow.open(p.id);
  try {
    await api.connect(p.id);
  } catch {
    // Hata auth-state "failed" ile akışa zaten geliyor
  }
  await reloadProfiles(); // sertifika / realm seçimi kaydedilmiş olabilir
}

async function disconnect() {
  try {
    await api.disconnect();
  } catch (e) {
    showToast(String(e));
  }
}

async function start() {
  if (started) return;
  started = true;
  await Promise.all([reloadProfiles(), refreshEnv()]);
  status.value = await api.getStatus();
  health.value = await api.getHealth();
  await pullTunnelLogs();

  const unlisten: UnlistenFn[] = [
    await listen<Status | null>("vpn-status", async (e) => {
      const wasRunning = !!status.value;
      // Yeni tünel başlıyor: uzantının log sırası sıfırdan başlar. connected -> connecting ise
      // aynı tünelin ağ değişiminde yeniden bağlanmasıdır; sıra devam eder
      const prevState = status.value?.state;
      if (e.payload?.state === "connecting" && prevState !== "connecting" && prevState !== "connected") {
        lastSeq = 0;
        logEpoch += 1;
      }
      status.value = e.payload;
      flow.onStatus(e.payload);
      if (!!e.payload !== wasRunning) await refreshEnv();
      await pullTunnelLogs();
    }),
    await listen<AuthState>("auth-state", (e) => {
      const finished = e.payload.phase === "done" || e.payload.phase === "failed";
      auth.value = finished ? null : e.payload;
      flow.onAuthState(e.payload);
    }),
    await listen<string>("auth-log", (e) => {
      pushLog({ key: `a${++authSeq}`, text: e.payload, source: "auth" });
      flow.onLog(e.payload);
    }),
    await listen<Prompt>("auth-prompt", (e) => flow.onPrompt(e.payload)),
    // Kayıtlı görünen şifre depoda bulunamadıysa işaret kaldırılır; liste tazelenir
    await listen("profiles-changed", () => reloadProfiles()),
    await listen("auth-prompt-closed", () => flow.onPromptClosed()),
    await listen<string>("toast", (e) => showToast(e.payload)),
    await listen<Health | null>("health", (e) => (health.value = e.payload)),
  ];
  const timer = window.setInterval(() => (now.value = Date.now()), 1000);
  return () => {
    unlisten.forEach((u) => u());
    clearInterval(timer);
    started = false;
  };
}

export function useVpn() {
  return {
    profiles,
    status,
    env,
    auth,
    logs,
    toast,
    health,
    healthOf: (p: Profile) => (health.value?.profile_id === p.id ? health.value : null),
    tunnelReady,
    canConnect,
    flow,
    stateOf,
    duration,
    showToast,
    refreshEnv,
    reloadProfiles,
    connect,
    disconnect,
    start,
    clearLogs: () => (logs.value = []),
  };
}
