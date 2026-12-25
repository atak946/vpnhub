import { computed, ref } from "vue";
import { listen } from "@tauri-apps/api/event";
import { api, type SshPhase, type SshPromptEvent, type SshTunnel, type SshTunnelState } from "../api";
import { useVpn } from "./useVpn";

// useVpn gibi: durum modül seviyesinde paylaşılıyor
const tunnels = ref<SshTunnel[]>([]);
const states = ref<SshTunnelState[]>([]);
/** Aynı anda birden çok tünel soru sorabilir; sırayla gösterilir */
const prompts = ref<SshPromptEvent[]>([]);
const prompt = computed(() => prompts.value[0] ?? null);
const loadError = ref<string | null>(null);

let started = false;

const PHASE_TEXT: Record<SshPhase, string> = {
  off: "Kapalı",
  connecting: "Bağlanıyor…",
  connected: "Bağlı",
  reconnecting: "Yeniden bağlanıyor…",
  failed: "Bağlanamadı",
};

async function refresh() {
  try {
    tunnels.value = await api.listSshTunnels();
    loadError.value = null;
  } catch (e) {
    loadError.value = String(e);
  }
}

function addPrompt(p: SshPromptEvent) {
  if (!prompts.value.some((x) => x.prompt_id === p.prompt_id)) prompts.value.push(p);
}

/** Uygulama boyunca bir kez; dinleyiciler pencereyle birlikte yaşar */
async function start() {
  if (started) return;
  started = true;
  await Promise.all([
    listen<SshTunnelState[]>("ssh-tunnels", (e) => {
      states.value = e.payload;
      // Kayıt da değişmiş olabilir (onaylanan kimlik, kaydedilen parola, başka penceredeki düzenleme)
      void refresh();
    }),
    listen<SshPromptEvent>("ssh-prompt", (e) => addPrompt(e.payload)),
    listen<number>("ssh-prompt-closed", (e) => {
      prompts.value = prompts.value.filter((p) => p.prompt_id !== e.payload);
    }),
  ]);
  states.value = await api.sshTunnelStates();
  (await api.pendingSshPrompts()).forEach(addPrompt);
  await refresh();
}

function stateOf(id: string): SshTunnelState {
  return states.value.find((s) => s.id === id) ?? { id, phase: "off", since: null, message: null, forwards: [] };
}

/** Kesilebilecek durumda mı: bağlı ya da bağlanmaya çalışıyor */
function isOpen(id: string): boolean {
  return !["off", "failed"].includes(stateOf(id).phase);
}

export function useSshTunnels() {
  const { showToast } = useVpn();
  const guarded = (p: Promise<unknown>) => p.catch((e) => showToast(String(e)));

  return {
    tunnels,
    states,
    prompt,
    loadError,
    stateOf,
    isOpen,
    phaseText: (phase: SshPhase) => PHASE_TEXT[phase],
    start,
    refresh,
    toggle: (id: string) => guarded(isOpen(id) ? api.disconnectSshTunnel(id) : api.connectSshTunnel(id)),
    remove: (id: string) => guarded(api.deleteSshTunnel(id)),
    /** value null: vazgeçildi */
    answer(promptId: number, value: string | null, remember: boolean) {
      prompts.value = prompts.value.filter((p) => p.prompt_id !== promptId);
      void guarded(api.answerSshPrompt(promptId, value, remember));
    },
  };
}
