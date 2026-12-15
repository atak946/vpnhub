import { ref, type Ref } from "vue";
import { api, CANCELLED, type AuthState, type Profile, type Prompt, type Status } from "../api";
import { text } from "../platform";

export type StepKey = "server" | "realm" | "password" | "otp" | "cert" | "hostcheck" | "tunnel" | "connected";
export interface Step {
  key: StepKey;
  label: string;
  detail: string | null;
  done: boolean;
}

export type FlowPhase = "auth" | "tunnel" | "connected" | "failed";
export interface FlowSession {
  profileId: string;
  phase: FlowPhase;
  steps: Step[];
  prompt: Prompt | null;
  error: string | null;
  /** Helper bağlantı isteğini kabul etti; bundan sonraki durum olayları bu denemeye ait */
  accepted: boolean;
  visible: boolean;
}

const SUCCESS_CLOSE_MS = 1400;
/** İkinci faktör alanları: Juniper/nc modunda "password#2", diğerlerinde token/OTP */
export const SECOND_FACTOR = /password#\d|token|passcode|secondary|otp|verification code/i;

const STEP_LABELS: Record<StepKey, string> = {
  server: "Sunucuya bağlanılıyor",
  realm: "Realm",
  password: "Şifre",
  otp: "Doğrulama kodu",
  cert: "Sunucu sertifikası",
  hostcheck: "Cihaz kontrolü (Host Checker)",
  tunnel: "Tünel kuruluyor",
  connected: "Bağlandı",
};

/** openconnect log satırından hangi adıma geçildiğini çıkarır */
function stepFromLog(line: string): { key: StepKey; detail?: string } | null {
  const saved = line.match(/^→ (.+) \(kayıtlı seçim\)$/);
  if (saved) return { key: "realm", detail: saved[1] };
  if (/Connected to HTTPS|Got HTTP response/i.test(line)) return { key: "server" };
  if (/realm/i.test(line)) return { key: "realm" };
  if (SECOND_FACTOR.test(line)) return { key: "otp" };
  if (/^password:/i.test(line.trim())) return { key: "password" };
  if (/token|passcode|secondary|otp/i.test(line)) return { key: "otp" };
  if (/tncc|host ?checker|DSPREAUTH/i.test(line)) return { key: "hostcheck" };
  return null;
}

function stepFromPrompt(p: Prompt): StepKey {
  if (/to accept/i.test(p.text)) return "cert";
  if (p.options.length) return "realm";
  if (SECOND_FACTOR.test(p.text)) return "otp";
  if (/password/i.test(p.text)) return "password";
  return "otp";
}

/** Bilinen openconnect hatalarını kullanıcının anlayacağı dile çevirir */
export function explainError(msg: string): string {
  if (/Host Checker/i.test(msg)) return "Sunucu cihaz kontrolü (Host Checker) istiyor. Profilde VPN türünü “Juniper Network Connect” yap.";
  if (/Login failed|authentication failed|Invalid user|incorrect/i.test(msg)) return "Giriş reddedildi: kullanıcı adı, şifre ya da doğrulama kodu hatalı.";
  if (/zaman aşımı|timed out|timeout/i.test(msg)) return "Sunucu zamanında cevap vermedi. İnternet bağlantını kontrol edip tekrar dene.";
  if (/certificate/i.test(msg)) return "Sunucu sertifikası doğrulanamadı. Sertifika değiştiyse profilden sıfırlayabilirsin.";
  if (/Ağ uzantısı|Kontrol aracı|\/Applications/i.test(msg)) return msg;
  return "Bağlantı kurulamadı.";
}

interface Deps {
  status: Ref<Status | null>;
  profiles: Ref<Profile[]>;
  reloadProfiles: () => Promise<void>;
}

export function useConnectFlow({ status, profiles, reloadProfiles }: Deps) {
  const session = ref<FlowSession | null>(null);
  let closeTimer: number | undefined;

  const update = (patch: Partial<FlowSession>) => {
    if (session.value) session.value = { ...session.value, ...patch };
  };

  /** Adıma geç: öncekiler tamamlanır, adım yoksa eklenir */
  function advance(key: StepKey, opts: { detail?: string | null; done?: boolean } = {}) {
    const s = session.value;
    if (!s) return;
    const exists = s.steps.some((x) => x.key === key);
    const closed = s.steps.map((x) => (x.key === key ? x : { ...x, done: true }));
    const steps = exists
      ? closed.map((x) => (x.key === key ? { ...x, detail: opts.detail ?? x.detail, done: opts.done ?? x.done } : x))
      : [...closed, { key, label: STEP_LABELS[key], detail: opts.detail ?? null, done: opts.done ?? false }];
    update({ steps });
  }

  function open(profileId: string) {
    clearTimeout(closeTimer);
    session.value = {
      profileId,
      phase: "auth",
      steps: [{ key: "server", label: STEP_LABELS.server, detail: null, done: false }],
      prompt: null,
      error: null,
      accepted: false,
      visible: true,
    };
  }

  function fail(message: string) {
    update({ phase: "failed", error: message, prompt: null, visible: true });
  }

  function close() {
    clearTimeout(closeTimer);
    session.value = null;
  }

  function onLog(line: string) {
    if (!session.value || session.value.phase !== "auth") return;
    const hit = stepFromLog(line);
    if (!hit) return;
    if (hit.key === "realm" && hit.detail) return advance("realm", { detail: hit.detail, done: true });
    if (hit.key === "password") {
      const p = profiles.value.find((x) => x.id === session.value?.profileId);
      return advance("password", p?.has_password ? { detail: "Keychain'den girildi", done: true } : {});
    }
    advance(hit.key);
  }

  function onPrompt(p: Prompt) {
    if (!session.value || session.value.profileId !== p.profile_id) open(p.profile_id);
    advance(stepFromPrompt(p));
    update({ prompt: p, visible: true });
  }

  function onPromptClosed() {
    update({ prompt: null });
  }

  async function answer(value: string | null, detail?: string) {
    const s = session.value;
    if (!s?.prompt) return;
    const key = stepFromPrompt(s.prompt);
    update({ prompt: null });
    if (value === null) return cancel();
    advance(key, { detail: detail ?? null, done: true });
    try {
      await api.authRespond(value);
    } catch (e) {
      fail(String(e));
    }
  }

  function onAuthState(a: AuthState) {
    // Tray'den başlatılan bağlantı da pencerede görünsün
    if (!session.value && a.phase === "authenticating") open(a.profile_id);
    const s = session.value;
    if (!s || s.profileId !== a.profile_id) return;
    if (a.phase === "connecting") {
      update({ phase: "tunnel" });
      advance("tunnel");
    } else if (a.phase === "done") {
      update({ accepted: true });
      // "connected" olayı bu cevaptan önce gelmiş olabilir; bir daha gelmez ve akış asılı kalırdı
      if (status.value?.state === "connected") onStatus(status.value);
    } else if (a.phase === "failed") {
      if (a.message === CANCELLED) close();
      else fail(a.message ?? "Bilinmeyen hata");
    }
  }

  function onStatus(st: Status | null) {
    const s = session.value;
    if (!s || !s.accepted || s.phase !== "tunnel") return;
    if (!st) return fail(text.tunnelNoAnswer);
    if (st.profile_id !== s.profileId) return;
    if (st.state === "connected") {
      advance("connected", { done: true });
      update({ phase: "connected" });
      void reloadProfiles();
      closeTimer = window.setTimeout(close, SUCCESS_CLOSE_MS);
    } else if (st.state === "failed" || st.state === "idle") {
      fail(st.last_error ?? "Tünel kurulamadı.");
    }
  }

  async function cancel() {
    const s = session.value;
    if (!s) return;
    if (s.phase === "auth") {
      await api.cancelConnect();
      close();
    } else if (s.phase === "tunnel") {
      close();
      await api.disconnect().catch(() => undefined);
    } else {
      close();
    }
  }

  const setVisible = (visible: boolean) => update({ visible });

  return { session, open, close, cancel, answer, setVisible, onLog, onPrompt, onPromptClosed, onAuthState, onStatus };
}
