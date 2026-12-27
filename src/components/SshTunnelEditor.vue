<script setup lang="ts">
import { computed, onMounted, onUnmounted, reactive, ref } from "vue";
import { api, type SshTunnel } from "../api";
import { text } from "../platform";
import Icon from "./Icon.vue";

const props = defineProps<{ tunnel: SshTunnel | null }>();
const emit = defineEmits<{ (e: "close"): void; (e: "saved", t: SshTunnel): void }>();

type Row = { key: number; label: string; localPort: string; remoteHost: string; remotePort: string };

let nextKey = 0;
const emptyRow = (): Row => ({ key: nextKey++, label: "", localPort: "", remoteHost: "", remotePort: "" });

const t = props.tunnel;
// Portlar metin tutulur: boş ya da hatalı değer kaydederken anlaşılır biçimde reddedilsin
const form = reactive({
  name: t?.name ?? "",
  host: t?.host ?? "",
  port: String(t?.port ?? 22),
  username: t?.username ?? "",
  autoStart: t?.auto_start ?? false,
  autoReconnect: t?.auto_reconnect ?? true,
  rows: t?.forwards.map((f): Row => ({
    key: nextKey++,
    label: f.label,
    localPort: String(f.local_port),
    remoteHost: f.remote_host,
    remotePort: String(f.remote_port),
  })) ?? [emptyRow()],
});
const password = ref("");
const hasPassword = ref(t?.has_password ?? false);
const hostKey = ref(t?.host_key ?? null);
const saving = ref(false);
const error = ref<string | null>(null);

/** Parola girildiği sunucuya aittir; adres ya da kullanıcı değişince arka uç kayıtlı olanı siler */
const passwordDropped = computed(
  () =>
    hasPassword.value &&
    !!t &&
    (form.host.trim() !== t.host || form.port.trim() !== String(t.port) || form.username.trim() !== t.username),
);
const passwordHint = computed(() => {
  if (passwordDropped.value) return "Sunucu değişti — parolayı yeniden yaz";
  return hasPassword.value ? "Kayıtlı — değiştirmek için yaz" : "Boşsa bağlanırken sorulur";
});

function port(value: string, what: string): number {
  const n = Number(value.trim());
  if (!/^\d+$/.test(value.trim()) || n < 1 || n > 65535) throw `${what} 1-65535 arasında bir sayı olmalı`;
  return n;
}

async function save() {
  error.value = null;
  saving.value = true;
  try {
    const tunnel: SshTunnel = {
      id: t?.id ?? "",
      name: form.name,
      host: form.host,
      port: port(form.port, "SSH portu"),
      username: form.username,
      forwards: form.rows.map((r) => ({
        label: r.label,
        local_port: port(r.localPort, "Yerel port"),
        remote_host: r.remoteHost,
        remote_port: port(r.remotePort, "Hedef port"),
      })),
      host_key: null,
      has_password: false,
      auto_start: form.autoStart,
      auto_reconnect: form.autoReconnect,
    };
    emit("saved", await api.saveSshTunnel(tunnel, password.value || null));
  } catch (e) {
    error.value = String(e);
  } finally {
    saving.value = false;
  }
}

async function forgetPassword() {
  if (!t) return;
  try {
    await api.forgetSshPassword(t.id);
    hasPassword.value = false;
  } catch (e) {
    error.value = String(e);
  }
}

async function resetHostKey() {
  if (!t) return;
  try {
    await api.resetSshHostKey(t.id);
    hostKey.value = null;
  } catch (e) {
    error.value = String(e);
  }
}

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
        <h2>{{ t ? "Tüneli düzenle" : "Yeni SSH tüneli" }}</h2>
        <button type="button" class="icon-btn" title="Kapat (Esc)" @click="emit('close')"><Icon name="x" :size="15" /></button>
      </header>

      <div class="editor__body">
        <label class="field">
          <span class="field__label">Ad</span>
          <input v-model="form.name" class="input" placeholder="Sunucum" required autofocus />
        </label>
        <div class="editor__row editor__row--host">
          <label class="field">
            <span class="field__label">Sunucu</span>
            <input v-model="form.host" class="input" placeholder="ssh.example.com" required autocomplete="off" spellcheck="false" />
          </label>
          <label class="field">
            <span class="field__label">SSH portu</span>
            <input v-model="form.port" class="input" inputmode="numeric" required />
          </label>
        </div>
        <div class="editor__row">
          <label class="field">
            <span class="field__label">Kullanıcı adı</span>
            <input v-model="form.username" class="input" required autocomplete="off" spellcheck="false" />
          </label>
          <label class="field">
            <span class="field__label">Parola</span>
            <input v-model="password" class="input" type="password" autocomplete="new-password" :placeholder="passwordHint" />
          </label>
        </div>

        <fieldset class="ports">
          <legend class="field__label">Port yönlendirmeleri</legend>
          <div class="ports__row ports__head" aria-hidden="true">
            <span>Bu bilgisayarda</span><span>Hedef adres</span><span>Hedef port</span><span>Etiket</span><span />
          </div>
          <div v-for="(r, i) in form.rows" :key="r.key" class="ports__row">
            <input v-model="r.localPort" class="input" inputmode="numeric" placeholder="15432" required aria-label="Yerel port" />
            <input v-model="r.remoteHost" class="input" placeholder="10.0.0.5" required spellcheck="false" aria-label="Hedef adres" />
            <input v-model="r.remotePort" class="input" inputmode="numeric" placeholder="5432" required aria-label="Hedef port" />
            <input v-model="r.label" class="input" placeholder="Veritabanı" aria-label="Etiket" />
            <button
              type="button"
              class="icon-btn"
              title="Yönlendirmeyi kaldır"
              :disabled="form.rows.length === 1"
              @click="form.rows.splice(i, 1)"
            >
              <Icon name="x" :size="13" />
            </button>
          </div>
          <button type="button" class="btn btn--quiet ports__add" @click="form.rows.push(emptyRow())">
            <Icon name="plus" :size="13" /> Yönlendirme ekle
          </button>
          <span class="hint">Hedef adres sunucunun gördüğü adrestir. Sunucunun kendisi için 127.0.0.1 yaz.</span>
        </fieldset>

        <label class="check"><input v-model="form.autoStart" type="checkbox" /> Uygulama açılınca bağlan</label>
        <label class="check"><input v-model="form.autoReconnect" type="checkbox" /> Koparsa yeniden bağlan</label>

        <ul v-if="hasPassword || hostKey" class="saved">
          <li v-if="hasPassword">
            <Icon name="lock" :size="14" />
            <span>Parola {{ text.secretStore }}</span>
            <button type="button" class="btn btn--link" @click="forgetPassword">Parolayı sil</button>
          </li>
          <li v-if="hostKey">
            <Icon name="shield" :size="14" />
            <span class="saved__key" :title="hostKey">Sunucu kimliği <code>{{ hostKey }}</code></span>
            <button type="button" class="btn btn--link" title="Sonraki bağlantıda yeniden onaylatılır" @click="resetHostKey">
              Sıfırla
            </button>
          </li>
        </ul>

        <p v-if="error" class="editor__error" role="alert">{{ error }}</p>
      </div>

      <footer class="editor__foot">
        <button type="button" class="btn" @click="emit('close')">Vazgeç</button>
        <button type="submit" class="btn btn--primary" :disabled="saving">{{ saving ? "Kaydediliyor…" : "Kaydet" }}</button>
      </footer>
    </form>
  </div>
</template>

<style scoped>
.editor { width: min(600px, 100%); }
.editor__head { display: flex; align-items: center; gap: 12px; padding: 18px 16px 6px 20px; }
.editor__head h2 { flex: 1; font-size: 16px; font-weight: 600; }
.editor__body { display: flex; flex-direction: column; gap: 14px; padding: 12px 20px 18px; }
.editor__row { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; }
.editor__row--host { grid-template-columns: 1fr 110px; }
.editor__error {
  padding: 10px 12px;
  border-radius: 8px;
  font-size: 13px;
  color: var(--red);
  background: color-mix(in srgb, var(--red) 8%, transparent);
}
.editor__foot {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  padding: 12px 16px;
  border-top: 0.5px solid var(--border-default);
  background: var(--bg-secondary);
}

.ports { display: flex; flex-direction: column; gap: 8px; min-width: 0; margin: 0; padding: 0; border: none; }
.ports legend { margin-bottom: 6px; padding: 0; }
.ports__row { display: grid; grid-template-columns: 1fr 1.6fr 0.9fr 1.3fr 28px; align-items: center; gap: 8px; }
.ports__row .input { min-width: 0; }
.ports__head { font-size: 12px; color: var(--text-muted); }
.ports__add { align-self: flex-start; }
.hint { font-size: 12px; color: var(--text-muted); }
.check { display: flex; align-items: center; gap: 8px; font-size: 13px; }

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
.saved li { display: flex; align-items: center; gap: 10px; min-height: 36px; font-size: 13px; color: var(--text-secondary); }
.saved li + li { border-top: 0.5px solid var(--border-subtle); }
.saved li > svg { flex-shrink: 0; color: var(--green); }
.saved li > span { flex: 1; min-width: 0; }
.saved__key { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.saved code { font-size: 11.5px; }
</style>
