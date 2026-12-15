<script setup lang="ts">
import { computed, onMounted, onUnmounted, reactive, ref } from "vue";
import { api, emptyProfile, OPENVPN, PROTOCOLS, protocolTile, type OvpnInspection, type Profile, type TotpAccount } from "../api";
import Icon from "./Icon.vue";
import { text } from "../platform";
import { readQr } from "../qr";

const props = defineProps<{ profile: Profile | null }>();
const emit = defineEmits<{ (e: "close"): void; (e: "saved", p: Profile): void }>();

const form = reactive<Profile>(
  props.profile
    ? { ...props.profile, choices: { ...props.profile.choices } }
    : emptyProfile(),
);
const password = ref("");
const totpSecret = ref("");
// Listeler textarea'da satır satır düzenlenir
const routesText = ref(form.routes.join("\n"));
const domainsText = ref(form.dns_domains.join("\n"));
const healthHost = ref(form.health_host ?? "");
const hasAdvanced = !!(form.routes.length || form.dns_domains.length || form.health_host || form.has_totp);
const showAdvanced = ref(hasAdvanced);

const toList = (text: string) =>
  text
    .split(/[\n,]/)
    .map((x) => x.trim().toLowerCase())
    .filter(Boolean);
const error = ref<string | null>(null);
const saving = ref(false);

const PLACEHOLDERS: Record<string, string> = {
  pulse: "vpn.firma.com.tr",
  nc: "vpn.firma.com.tr/yol",
  fortinet: "1.2.3.4:10443",
  gp: "vpn.firma.com",
  anyconnect: "vpn.firma.com/grup",
};

// OpenVPN: sunucu adresi yerine .ovpn dosyası. Metin kaydedilene kadar sadece burada tutulur.
const isOvpn = computed(() => form.protocol === OPENVPN);
const ovpnText = ref<string | null>(null);
const ovpnFile = ref("");
const ovpnInfo = ref<OvpnInspection | null>(null);
const ovpnInput = ref<HTMLInputElement | null>(null);
const ovpnSummary = computed(() => ovpnInfo.value?.summary ?? form.ovpn);
const needsCredentials = computed(() => !isOvpn.value || !!ovpnSummary.value?.auth_user_pass);

async function pickOvpn(e: Event) {
  const input = e.target as HTMLInputElement;
  const file = input.files?.[0];
  if (!file) return;
  error.value = null;
  try {
    const text = await file.text();
    ovpnInfo.value = await api.inspectOvpn(text);
    ovpnText.value = text;
    ovpnFile.value = file.name;
    if (!form.name.trim()) form.name = file.name.replace(/\.(ovpn|conf)$/i, "");
  } catch (err) {
    ovpnInfo.value = null;
    ovpnText.value = null;
    ovpnFile.value = "";
    error.value = String(err);
  } finally {
    input.value = "";
  }
}

// Authenticator'ın aktarma QR'ı (ya da ilk kurulum QR'ı) görsel dosyasından okunur
const qrInput = ref<HTMLInputElement | null>(null);
const qrAccounts = ref<TotpAccount[]>([]);
const qrMessage = ref("");

function useAccount(a: TotpAccount) {
  totpSecret.value = a.secret;
  qrAccounts.value = [];
  qrMessage.value = `${a.label} okundu. Kaydet'e basınca eklenir.`;
}

async function pickQr(e: Event) {
  const input = e.target as HTMLInputElement;
  const file = input.files?.[0];
  if (!file) return;
  error.value = null;
  qrMessage.value = "";
  qrAccounts.value = [];
  try {
    const content = await readQr(file);
    if (!content) throw "Görselde QR kodu bulunamadı. QR'ın tamamı net görünmeli.";
    const accounts = await api.readTotpQr(content);
    if (accounts.length === 1) useAccount(accounts[0]);
    else qrAccounts.value = accounts;
  } catch (err) {
    error.value = String(err);
  } finally {
    input.value = "";
  }
}

const tile = computed(() => protocolTile(form.protocol));
const savedChoices = computed(() => Object.entries(form.choices ?? {}));
const protocolChanged = computed(
  () =>
    !isOvpn.value &&
    !!props.profile &&
    (props.profile.protocol !== form.protocol || props.profile.server !== form.server.trim()),
);

async function save() {
  error.value = null;
  if (isOvpn.value && !ovpnSummary.value) {
    error.value = "OpenVPN profil dosyası (.ovpn) seçin";
    return;
  }
  saving.value = true;
  try {
    const saved = await api.saveProfile(
      {
        ...form,
        name: form.name.trim(),
        server: isOvpn.value ? (ovpnSummary.value?.remote ?? "") : form.server.trim(),
        ovpn: isOvpn.value ? (ovpnSummary.value ?? null) : null,
        username: form.username.trim(),
        routes: toList(routesText.value),
        dns_domains: toList(domainsText.value),
        health_host: healthHost.value.trim() || null,
      },
      password.value || null,
      isOvpn.value ? ovpnText.value : null,
    );
    if (totpSecret.value.trim()) await api.setTotp(saved.id, totpSecret.value);
    emit("saved", saved);
  } catch (e) {
    error.value = String(e);
  } finally {
    saving.value = false;
  }
}

async function run(action: () => Promise<void>) {
  try {
    await action();
  } catch (e) {
    error.value = String(e);
  }
}

const forgetPassword = () =>
  run(async () => {
    await api.forgetPassword(form.id);
    form.has_password = false;
  });
const resetCert = () =>
  run(async () => {
    await api.resetServercert(form.id);
    form.servercert = null;
  });
const forgetTotp = () =>
  run(async () => {
    await api.forgetTotp(form.id);
    form.has_totp = false;
  });
const resetChoices = () =>
  run(async () => {
    await api.resetChoices(form.id);
    form.choices = {};
  });

function onKey(e: KeyboardEvent) {
  if (e.key === "Escape") emit("close");
}
onMounted(() => window.addEventListener("keydown", onKey));
onUnmounted(() => window.removeEventListener("keydown", onKey));
</script>

<template>
  <div class="backdrop" @click.self="emit('close')">
    <form class="sheet editor" @submit.prevent="save">
      <header class="editor__head">
        <div class="tile" :style="{ background: tile.color }">{{ tile.short }}</div>
        <h2>{{ form.id ? "Profili düzenle" : "Yeni VPN profili" }}</h2>
        <button type="button" class="icon-btn" title="Kapat (Esc)" @click="emit('close')"><Icon name="x" :size="15" /></button>
      </header>

      <div class="editor__body">
        <div class="editor__row">
          <label class="field">
            <span class="field__label">Ad</span>
            <input v-model="form.name" class="input" placeholder="Şirket VPN" required autofocus />
          </label>
          <label class="field">
            <span class="field__label">VPN türü</span>
            <select v-model="form.protocol" class="input">
              <option v-for="p in PROTOCOLS" :key="p.value" :value="p.value">{{ p.label }}</option>
            </select>
          </label>
        </div>

        <div v-if="isOvpn" class="field">
          <span class="field__label">OpenVPN profili</span>
          <div class="ovpn">
            <div class="ovpn__info">
              <template v-if="ovpnSummary">
                <code class="ovpn__remote">{{ ovpnSummary.remote }}</code>
                <span class="ovpn__meta">
                  {{ ovpnFile || "Kayıtlı profil" }}
                  <template v-if="ovpnSummary.auth_user_pass"> · kullanıcı adı/şifre</template>
                  <template v-else> · sertifika ile</template>
                  <template v-if="ovpnSummary.static_challenge"> · ek kod</template>
                </span>
              </template>
              <span v-else class="ovpn__meta">Sağlayıcının verdiği tek dosyalık .ovpn profilini seç.</span>
            </div>
            <button type="button" class="btn" @click="ovpnInput?.click()">
              {{ ovpnSummary ? "Değiştir" : "Dosya seç…" }}
            </button>
            <input ref="ovpnInput" type="file" accept=".ovpn,.conf" hidden @change="pickOvpn" />
          </div>
          <span v-if="ovpnInfo?.removed.length" class="field__hint field__hint--warn">
            Bu bilgisayarda betik çalıştıran ya da dosya yazan satırlar çıkarıldı: {{ ovpnInfo.removed.join(", ") }}
          </span>
          <span v-if="ovpnSummary?.static_challenge" class="field__hint">
            Bağlanırken "{{ ovpnSummary.static_challenge }}" sorulur; TOTP anahtarını kaydedersen kod otomatik girilir.
          </span>
          <span v-if="ovpnSummary?.key_password_required" class="field__hint">
            Özel anahtar parolalı: her bağlantıda sorulur.
          </span>
        </div>

        <label v-else class="field">
          <span class="field__label">Sunucu</span>
          <input
            v-model="form.server"
            class="input mono"
            :placeholder="PLACEHOLDERS[form.protocol] ?? 'vpn.firma.com'"
            required
            spellcheck="false"
          />
        </label>
        <p v-if="protocolChanged" class="editor__warn">
          Sunucu ya da tür değişince kayıtlı sertifika onayı ve seçimler sıfırlanır.
        </p>

        <div v-if="needsCredentials" class="editor__row">
          <label class="field">
            <span class="field__label">Kullanıcı adı</span>
            <input v-model="form.username" class="input" autocomplete="off" spellcheck="false" />
          </label>
          <label class="field">
            <span class="field__label">Şifre</span>
            <input
              v-model="password"
              class="input"
              type="password"
              autocomplete="new-password"
              :placeholder="form.has_password ? 'Kayıtlı — değiştirmek için yaz' : 'Boşsa her seferinde sorulur'"
            />
          </label>
        </div>

        <button type="button" class="advanced-toggle" :aria-expanded="showAdvanced" @click="showAdvanced = !showAdvanced">
          <Icon name="settings" :size="14" />
          Gelişmiş: split tunnel, DNS, sağlık kontrolü, otomatik kod
          <span class="advanced-toggle__chev">{{ showAdvanced ? "−" : "+" }}</span>
        </button>

        <div v-if="showAdvanced" class="advanced">
          <div class="editor__row">
            <label class="field">
              <span class="field__label">Sadece bu ağlar VPN'den geçsin</span>
              <textarea v-model="routesText" class="input mono" rows="3" spellcheck="false" placeholder="10.0.0.0/8&#10;192.168.50.0/24" />
              <span class="field__hint">Boşsa sunucunun belirlediği gibi (genelde tüm trafik).</span>
            </label>
            <label class="field">
              <span class="field__label">Bu alan adları VPN DNS'inden</span>
              <textarea v-model="domainsText" class="input mono" rows="3" spellcheck="false" placeholder="corp.local&#10;intranet.firma.com.tr" />
              <span class="field__hint">Doluysa diğer adresler kendi DNS'inden çözülür.</span>
            </label>
          </div>

          <label class="field">
            <span class="field__label">Sağlık kontrolü adresi</span>
            <input v-model="healthHost" class="input mono" spellcheck="false" placeholder="10.0.0.1 ya da intranet.corp.local" />
            <span class="field__hint">Bağlıyken 20 sn'de bir ping atılır; tünel açık ama iç ağa erişilemiyorsa uyarır.</span>
          </label>

          <div class="field">
            <label class="field__label" for="totp-secret">Authenticator anahtarı (TOTP)</label>
            <div class="totp">
              <input
                id="totp-secret"
                v-model="totpSecret"
                class="input mono"
                type="password"
                autocomplete="off"
                :placeholder="form.has_totp ? 'Kayıtlı — değiştirmek için yapıştır' : 'Base32 anahtar ya da otpauth:// adresi'"
              />
              <button type="button" class="btn" @click="qrInput?.click()">QR görseli seç…</button>
              <input ref="qrInput" type="file" accept="image/*" hidden @change="pickQr" />
            </div>
            <div v-if="qrAccounts.length" class="totp__accounts">
              <span class="field__hint">VPN hesabını seç:</span>
              <button v-for="(a, i) in qrAccounts" :key="i" type="button" class="btn" @click="useAccount(a)">{{ a.label }}</button>
            </div>
            <span v-if="qrMessage" class="field__hint" role="status">{{ qrMessage }}</span>
            <span class="field__hint">
              Google Authenticator: Hesapları aktar → Dışa aktar → VPN hesabı. QR'ın görselini seç; bu bilgisayarda okunur.
              Ekledikten sonra görseli sil.
            </span>
            <span class="field__hint field__hint--warn">
              Kod otomatik üretilir, telefon gerekmez. Bu, ikinci faktörü bu bilgisayara taşır; şirket politikana uygun olduğundan emin ol.
            </span>
          </div>
        </div>

        <ul v-if="form.id && (form.has_password || form.has_totp || form.servercert || savedChoices.length)" class="saved">
          <li v-if="form.has_password">
            <Icon name="lock" :size="14" />
            <span>Şifre {{ text.secretStore }}</span>
            <button type="button" class="btn btn--link" @click="forgetPassword">Unut</button>
          </li>
          <li v-if="form.has_totp">
            <Icon name="key" :size="14" />
            <span>TOTP anahtarı {{ text.secretStore }} · kod otomatik</span>
            <button type="button" class="btn btn--link" @click="forgetTotp">Unut</button>
          </li>
          <li v-for="[k, v] in savedChoices" :key="k">
            <Icon name="check" :size="14" />
            <span>{{ k }}: <code>{{ v }}</code></span>
            <button type="button" class="btn btn--link" @click="resetChoices">Sıfırla</button>
          </li>
          <li v-if="form.servercert">
            <Icon name="shield" :size="14" />
            <span class="saved__cert">Onaylı sertifika <code>{{ form.servercert }}</code></span>
            <button type="button" class="btn btn--link" @click="resetCert">Sıfırla</button>
          </li>
        </ul>

        <p v-if="error" class="editor__error">{{ error }}</p>
      </div>

      <footer class="editor__foot">
        <button type="button" class="btn" @click="emit('close')">Vazgeç</button>
        <button type="submit" class="btn btn--primary" :disabled="saving">{{ saving ? "Kaydediliyor…" : "Kaydet" }}</button>
      </footer>
    </form>
  </div>
</template>

<style scoped>
.editor { width: min(540px, 100%); }
.editor__head { display: flex; align-items: center; gap: 12px; padding: 18px 16px 6px 20px; }
.editor__head h2 { flex: 1; font-size: 16px; font-weight: 600; }
.editor__body { display: flex; flex-direction: column; gap: 14px; padding: 12px 20px 18px; }
.editor__row { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; }
.editor__warn { margin-top: -6px; font-size: 12.5px; color: #9a6a00; }
.editor__error {
  padding: 10px 12px;
  border-radius: 8px;
  font-size: 13px;
  color: var(--red);
  background: color-mix(in srgb, var(--red) 8%, transparent);
}

.field__hint { font-size: 12px; color: var(--text-muted); }

.ovpn {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 10px 10px 10px 14px;
  border-radius: 10px;
  background: var(--bg-secondary);
  box-shadow: inset 0 0 0 0.5px var(--border-default);
}
.ovpn__info { display: flex; flex: 1; min-width: 0; flex-direction: column; gap: 2px; }
.ovpn__remote { font-size: 13px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.ovpn__meta { font-size: 12px; color: var(--text-muted); }
.totp { display: flex; gap: 8px; }
.totp .input { flex: 1; min-width: 0; }
.totp .btn { flex-shrink: 0; }
.totp__accounts { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; }
.field__hint--warn { color: #9a6a00; }
textarea.input { resize: vertical; min-height: 64px; line-height: 1.5; }

.advanced-toggle {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 8px 2px;
  border: none;
  background: none;
  color: var(--text-secondary);
  font: inherit;
  font-size: 13px;
  font-weight: 500;
  cursor: pointer;
}
.advanced-toggle:hover { color: var(--text-primary); }
.advanced-toggle__chev { margin-left: auto; font-size: 16px; color: var(--text-muted); }
.advanced {
  display: flex;
  flex-direction: column;
  gap: 14px;
  padding: 14px;
  border-radius: 12px;
  background: var(--bg-secondary);
  box-shadow: inset 0 0 0 0.5px var(--border-default);
  animation: step-in 240ms var(--ease-spring);
}
@keyframes step-in { from { opacity: 0; transform: translateY(4px); } }

.saved {
  display: flex;
  flex-direction: column;
  margin: 2px 0 0;
  padding: 4px 12px;
  border-radius: 10px;
  list-style: none;
  background: var(--bg-secondary);
  box-shadow: inset 0 0 0 0.5px var(--border-default);
}
.saved li {
  display: flex;
  align-items: center;
  gap: 10px;
  min-height: 36px;
  font-size: 13px;
  color: var(--text-secondary);
}
.saved li + li { border-top: 0.5px solid var(--border-subtle); }
.saved li > svg { color: var(--green); flex-shrink: 0; }
.saved li > span { flex: 1; min-width: 0; }
.saved__cert { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.saved code { font-size: 11.5px; }

.editor__foot {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  padding: 12px 16px;
  border-top: 0.5px solid var(--border-default);
  background: var(--bg-secondary);
}
</style>
