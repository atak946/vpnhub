import { invoke } from "@tauri-apps/api/core";

export type VpnState = "idle" | "connecting" | "connected" | "disconnecting" | "failed";

export interface Profile {
  id: string;
  name: string;
  protocol: string;
  server: string;
  username: string;
  servercert: string | null;
  choices: Record<string, string>;
  has_password: boolean;
  has_totp: boolean;
  /** Split tunnel CIDR listesi; boşsa sunucunun rotaları */
  routes: string[];
  /** Sadece bu alan adları VPN DNS'ine sorulur */
  dns_domains: string[];
  /** Bağlıyken ping atılan iç adres */
  health_host: string | null;
  /** OpenVPN profil özeti (profil metni ayrı dosyada) */
  ovpn: OvpnSummary | null;
}

export interface OvpnSummary {
  remote: string;
  auth_user_pass: boolean;
  static_challenge: string | null;
  static_challenge_echo: boolean;
  key_password_required: boolean;
}

export interface OvpnInspection {
  summary: OvpnSummary;
  /** Profilden çıkarılan satırlar (yerel betikler, log dosyaları …) */
  removed: string[];
}

/** OpenVPN profilleri openconnect yerine OpenVPN 3 çekirdeğiyle bağlanır */
export const OPENVPN = "openvpn";

export const emptyProfile = (): Profile => ({
  id: "",
  name: "",
  protocol: "pulse",
  server: "",
  username: "",
  servercert: null,
  choices: {},
  has_password: false,
  has_totp: false,
  routes: [],
  dns_domains: [],
  health_host: null,
  ovpn: null,
});

export interface Health {
  profile_id: string;
  host: string;
  ok: boolean;
  latency_ms: number | null;
  checked_at: number;
}

export interface AppSettings {
  auto_reconnect: boolean;
  notifications: boolean;
  shortcut: string;
  launch_at_login: boolean;
}

export interface Status {
  state: VpnState;
  profile_id: string | null;
  profile_name: string | null;
  connected_since: number | null;
  last_error: string | null;
  log_seq: number;
}

export interface LogLine {
  seq: number;
  ts: number;
  text: string;
}

export interface Prompt {
  profile_id: string;
  profile_name: string;
  text: string;
  secret: boolean;
  options: string[];
  context: string[];
}

export interface TunnelStats {
  iface: string;
  ip: string;
  rx_bytes: number;
  tx_bytes: number;
}

export interface UpdateInfo {
  version: string;
  notes: string | null;
}

export interface AuthState {
  profile_id: string;
  phase: "authenticating" | "connecting" | "done" | "failed";
  message: string | null;
}

export type ExtensionState = "enabled" | "waiting_approval" | "not_installed" | "unknown";

export interface Environment {
  /** macOS ağ uzantısının durumu (tünel burada çalışır) */
  extension: ExtensionState;
  /** Uzantı kontrol aracının yolu; yoksa uygulama /Applications'ta değil */
  tunnelctl: string | null;
  /** Önceki sürümlerin root helper'ı hâlâ kurulu mu */
  legacy_helper_installed: boolean;
  /** Kimlik doğrulama için Homebrew openconnect */
  openconnect: string | null;
}

export const PROTOCOLS: { value: string; label: string }[] = [
  { value: "pulse", label: "Ivanti / Pulse Connect Secure" },
  { value: "fortinet", label: "Fortinet (FortiGate)" },
  { value: "gp", label: "Palo Alto GlobalProtect" },
  { value: "anyconnect", label: "Cisco AnyConnect" },
  { value: "f5", label: "F5 BIG-IP" },
  { value: "nc", label: "Juniper Network Connect (eski)" },
  { value: "array", label: "Array Networks" },
  { value: OPENVPN, label: "OpenVPN (.ovpn profili)" },
];

/** Kart kutucuğu: kısa harf + marka rengi */
export const PROTOCOL_TILES: Record<string, { short: string; color: string }> = {
  pulse: { short: "IV", color: "#0f7a6e" },
  nc: { short: "IV", color: "#0f7a6e" },
  fortinet: { short: "FG", color: "#d9363e" },
  gp: { short: "GP", color: "#e8590c" },
  anyconnect: { short: "AC", color: "#0b8fb3" },
  f5: { short: "F5", color: "#b4235a" },
  array: { short: "AR", color: "#5b4fc4" },
  openvpn: { short: "OV", color: "#c2581a" },
};
export const protocolTile = (p: string) => PROTOCOL_TILES[p] ?? { short: p.slice(0, 2).toUpperCase(), color: "#4f5869" };

/** Kimlik doğrulama iptal edildiğinde backend'in döndüğü hata (gösterilmez) */
export const CANCELLED = "İptal edildi";

export const protocolLabel = (p: string) => PROTOCOLS.find((x) => x.value === p)?.label ?? p;

export interface TotpAccount {
  label: string;
  secret: string;
}

export interface SshForward {
  label: string;
  local_port: number;
  remote_host: string;
  remote_port: number;
}

export interface SshTunnel {
  id: string;
  name: string;
  host: string;
  port: number;
  username: string;
  forwards: SshForward[];
  /** Onaylanan sunucu anahtarı (SHA256:...) */
  host_key: string | null;
  has_password: boolean;
  auto_start: boolean;
  auto_reconnect: boolean;
}

export type SshPhase = "off" | "connecting" | "connected" | "reconnecting" | "failed";

export interface SshTunnelState {
  id: string;
  phase: SshPhase;
  /** Bağlandığı an (unix sn) */
  since: number | null;
  message: string | null;
  forwards: { local_port: number; error: string | null }[];
}

export interface SshPromptEvent {
  prompt_id: number;
  tunnel_id: string;
  tunnel_name: string;
  prompt:
    | { kind: "host_key"; fingerprint: string }
    | { kind: "password"; retry: boolean }
    | { kind: "question"; text: string; secret: boolean };
}

export const api = {
  listSshTunnels: () => invoke<SshTunnel[]>("list_ssh_tunnels"),
  sshTunnelStates: () => invoke<SshTunnelState[]>("ssh_tunnel_states"),
  saveSshTunnel: (tunnel: SshTunnel, password: string | null) =>
    invoke<SshTunnel>("save_ssh_tunnel", { tunnel, password }),
  deleteSshTunnel: (id: string) => invoke<void>("delete_ssh_tunnel", { id }),
  connectSshTunnel: (id: string) => invoke<void>("connect_ssh_tunnel", { id }),
  disconnectSshTunnel: (id: string) => invoke<void>("disconnect_ssh_tunnel", { id }),
  forgetSshPassword: (id: string) => invoke<void>("forget_ssh_password", { id }),
  resetSshHostKey: (id: string) => invoke<void>("reset_ssh_host_key", { id }),
  answerSshPrompt: (promptId: number, value: string | null, remember: boolean) =>
    invoke<void>("answer_ssh_prompt", { promptId, value, remember }),
  pendingSshPrompts: () => invoke<SshPromptEvent[]>("pending_ssh_prompts"),
  listProfiles: () => invoke<Profile[]>("list_profiles"),
  saveProfile: (profile: Profile, password: string | null, ovpnConfig: string | null = null) =>
    invoke<Profile>("save_profile", { profile, password, ovpnConfig }),
  inspectOvpn: (text: string) => invoke<OvpnInspection>("inspect_ovpn", { text }),
  deleteProfile: (id: string) => invoke<void>("delete_profile", { id }),
  forgetPassword: (id: string) => invoke<void>("forget_password", { id }),
  resetServercert: (id: string) => invoke<void>("reset_servercert", { id }),
  resetChoices: (id: string) => invoke<void>("reset_choices", { id }),
  connect: (id: string) => invoke<void>("connect", { id }),
  disconnect: () => invoke<void>("disconnect"),
  authRespond: (value: string | null) => invoke<void>("auth_respond", { value }),
  cancelConnect: () => invoke<void>("cancel_connect"),
  tunnelStats: () => invoke<TunnelStats | null>("tunnel_stats"),
  /** action: "log" ya da "edit:<profilId>" */
  showMain: (action: string | null = null) => invoke<void>("show_main", { action }),
  quitApp: () => invoke<void>("quit_app"),
  getSettings: () => invoke<AppSettings>("get_settings"),
  setSettings: ({ launch_at_login, ...settings }: AppSettings) =>
    invoke<void>("set_settings", { settings, launchAtLogin: launch_at_login }),
  setTotp: (id: string, secret: string) => invoke<void>("set_totp", { id, secret }),
  readTotpQr: (text: string) => invoke<TotpAccount[]>("read_totp_qr", { text }),
  forgetTotp: (id: string) => invoke<void>("forget_totp", { id }),
  getHealth: () => invoke<Health | null>("get_health"),
  checkUpdate: () => invoke<UpdateInfo | null>("check_update"),
  installUpdate: () => invoke<void>("install_update"),
  getStatus: () => invoke<Status | null>("get_status"),
  getLogs: (since: number) => invoke<LogLine[]>("get_logs", { since }),
  environment: () => invoke<Environment>("environment"),
  activateExtension: () => invoke<ExtensionState>("activate_extension"),
  removeLegacyHelper: () => invoke<void>("remove_legacy_helper"),
};
