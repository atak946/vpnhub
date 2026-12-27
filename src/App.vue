<script setup lang="ts">
import { onMounted, onUnmounted, ref } from "vue";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { Profile, SshTunnel } from "./api";
import { useSshTunnels } from "./composables/useSshTunnels";
import { useVpn } from "./composables/useVpn";
import AppBand from "./components/AppBand.vue";
import ConnectSheet from "./components/ConnectSheet.vue";
import Icon from "./components/Icon.vue";
import LogDrawer from "./components/LogDrawer.vue";
import ProfileCard from "./components/ProfileCard.vue";
import ProfileEditor from "./components/ProfileEditor.vue";
import SettingsSheet from "./components/SettingsSheet.vue";
import SshPromptSheet from "./components/SshPromptSheet.vue";
import SshTunnelEditor from "./components/SshTunnelEditor.vue";
import SshTunnelList from "./components/SshTunnelList.vue";
import UpdateBanner from "./components/UpdateBanner.vue";
import SetupNotice from "./components/SetupNotice.vue";

const { profiles, env, toast, flow, start, reloadProfiles } = useVpn();

const editing = ref<Profile | null | undefined>(undefined); // undefined = kapalı, null = yeni
const editingTunnel = ref<SshTunnel | null | undefined>(undefined); // undefined = kapalı, null = yeni
const ssh = useSshTunnels();
const logOpen = ref(false);
const settingsOpen = ref(false);
async function onSaved() {
  editing.value = undefined;
  await reloadProfiles();
}

/** Menü çubuğu panelinden gelen istekler: "log" ya da "edit:<profilId>" */
function onMainAction(action: string) {
  if (action === "log") logOpen.value = true;
  if (action === "settings") settingsOpen.value = true;
  const editId = action.startsWith("edit:") ? action.slice("edit:".length) : null;
  if (editId) editing.value = profiles.value.find((p) => p.id === editId);
}

let stop: (() => void) | undefined;
let unlistenAction: UnlistenFn | undefined;
onMounted(async () => {
  void ssh.start();
  stop = await start();
  unlistenAction = await listen<string>("main-action", (e) => onMainAction(e.payload));
});
onUnmounted(() => {
  stop?.();
  unlistenAction?.();
});
</script>

<template>
  <div class="app">
    <AppBand :log-open="logOpen" @toggle-log="logOpen = !logOpen" @add="editing = null" @settings="settingsOpen = true" />

    <main class="main" :class="{ 'has-drawer': logOpen }">
      <section v-if="env && !env.openconnect" class="notice" data-tone="bad">
        <div class="notice__icon"><Icon name="alert" :size="18" /></div>
        <div class="notice__text">
          <strong>openconnect kurulu değil</strong>
          <p>Terminalde <code>brew install openconnect</code> çalıştırıp uygulamayı yeniden aç.</p>
        </div>
      </section>

      <UpdateBanner />
      <SetupNotice />

      <div class="section-head">
        <h2>VPN Profilleri</h2>
        <span class="muted">{{ profiles.length }} profil · aynı anda tek bağlantı</span>
      </div>

      <div v-if="!profiles.length" class="empty">
        <div class="empty__art"><Icon name="shield" :size="26" /></div>
        <strong>Henüz VPN profili yok</strong>
        <p>Firmanın VPN adresini ve kullanıcı adını ekle; şifre Keychain'de saklanır.</p>
        <button type="button" class="btn btn--primary" @click="editing = null"><Icon name="plus" :size="14" /> İlk profili ekle</button>
      </div>

      <div v-else class="grid">
        <ProfileCard v-for="p in profiles" :key="p.id" :profile="p" @edit="editing = $event" />
      </div>

      <SshTunnelList @add="editingTunnel = null" @edit="editingTunnel = $event" />

      <footer class="meta">
        <span v-if="env?.openconnect" class="mono">openconnect · {{ env.openconnect }}</span>
        <span class="meta__spacer" />
      </footer>
    </main>

    <LogDrawer :open="logOpen" @close="logOpen = false" />

    <ProfileEditor v-if="editing !== undefined" :profile="editing" @close="editing = undefined" @saved="onSaved" />
    <SshTunnelEditor
      v-if="editingTunnel !== undefined"
      :tunnel="editingTunnel"
      @close="editingTunnel = undefined"
      @saved="editingTunnel = undefined"
    />
    <SettingsSheet v-if="settingsOpen" @close="settingsOpen = false" />
    <ConnectSheet v-if="flow.session.value?.visible" :session="flow.session.value" />

    <SshPromptSheet v-if="ssh.prompt.value" :key="ssh.prompt.value.prompt_id" :event="ssh.prompt.value" />

    <Transition name="toast">
      <div v-if="toast" class="toast" role="status" @click="toast = null">{{ toast }}</div>
    </Transition>
  </div>
</template>

<style scoped>
.app { display: flex; flex-direction: column; height: 100vh; }
.main {
  flex: 1;
  overflow: auto;
  display: flex;
  flex-direction: column;
  gap: 16px;
  padding: 24px 28px 18px;
  transition: padding-bottom 320ms var(--ease-out);
}
.main.has-drawer { padding-bottom: calc(44vh + 18px); }

.notice {
  display: flex;
  align-items: center;
  gap: 14px;
  padding: 14px 16px;
  border-radius: 12px;
  background: var(--bg-surface);
  box-shadow: var(--shadow-card);
}
.notice__icon {
  display: grid;
  place-items: center;
  width: 38px;
  height: 38px;
  flex-shrink: 0;
  border-radius: 10px;
  color: #9a6a00;
  background: color-mix(in srgb, var(--yellow) 14%, transparent);
}
.notice[data-tone="bad"] .notice__icon { color: var(--red); background: color-mix(in srgb, var(--red) 10%, transparent); }
.notice__text { flex: 1; min-width: 0; }
.notice__text strong { font-size: 14px; }
.notice__text p { margin-top: 3px; font-size: 13px; line-height: 1.45; color: var(--text-secondary); }

.section-head { display: flex; align-items: baseline; gap: 10px; margin-top: 4px; }
.section-head h2 { font-size: 15px; font-weight: 600; }
.section-head span { font-size: 12.5px; }

.grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(min(380px, 100%), 1fr));
  gap: 12px;
}

.empty {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 8px;
  padding: 48px 20px;
  border-radius: 14px;
  text-align: center;
  background: var(--bg-surface);
  box-shadow: var(--shadow-card);
}
.empty__art {
  display: grid;
  place-items: center;
  width: 56px;
  height: 56px;
  margin-bottom: 6px;
  border-radius: 16px;
  color: #fff;
  background: linear-gradient(160deg, #3b7bf5, var(--air-strip));
  box-shadow: 0 8px 20px rgba(43, 53, 80, 0.25);
}
.empty p { max-width: 340px; margin-bottom: 8px; font-size: 13px; color: var(--text-secondary); }

.meta {
  display: flex;
  align-items: center;
  gap: 10px;
  margin-top: auto;
  padding-top: 12px;
  font-size: 11.5px;
  color: var(--text-muted);
}
.meta__spacer { flex: 1; }
.meta__danger { font-size: 12px; color: var(--text-muted); }
.meta__danger:hover:not(:disabled),
.meta__danger.is-confirm { color: var(--red); }

.toast {
  position: fixed;
  left: 50%;
  bottom: 22px;
  z-index: 60;
  max-width: min(560px, calc(100vw - 40px));
  padding: 11px 16px;
  border-radius: 12px;
  font-size: 13px;
  line-height: 1.4;
  color: #fff;
  background: var(--air-strip);
  box-shadow: 0 12px 30px rgba(20, 30, 55, 0.28);
  transform: translateX(-50%);
  cursor: pointer;
}
.toast-enter-active { transition: opacity 220ms ease-out, transform 320ms var(--ease-spring); }
.toast-leave-active { transition: opacity 160ms ease-in, transform 160ms ease-in; }
.toast-enter-from,
.toast-leave-to { opacity: 0; transform: translate(-50%, 10px); }
</style>
