<script setup lang="ts">
import { onMounted, onUnmounted, ref } from "vue";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { api, type UpdateInfo } from "../api";
import Icon from "./Icon.vue";

// Arka plan denetimi yeni sürüm bulunca gösterilir; kurulum kullanıcı onayıyla
const update = ref<UpdateInfo | null>(null);
const installing = ref(false);
const error = ref<string | null>(null);
let unlisten: UnlistenFn | undefined;

async function install() {
  installing.value = true;
  error.value = null;
  try {
    await api.installUpdate(); // başarıda uygulama yeniden başlar
  } catch (e) {
    error.value = String(e);
    installing.value = false;
  }
}

onMounted(async () => {
  unlisten = await listen<UpdateInfo>("update-available", (e) => (update.value = e.payload));
});
onUnmounted(() => unlisten?.());
</script>

<template>
  <section v-if="update" class="update">
    <div class="update__icon"><Icon name="download" :size="18" /></div>
    <div class="update__text">
      <strong>Yeni sürüm: {{ update.version }}</strong>
      <p v-if="error" class="update__error">{{ error }}</p>
      <p v-else>Kurulunca uygulama yeniden başlar; açık VPN bağlantısı kapanır.</p>
    </div>
    <button type="button" class="btn btn--quiet" :disabled="installing" @click="update = null">Sonra</button>
    <button type="button" class="btn btn--primary" :disabled="installing" @click="install">
      <span v-if="installing" class="spinner" />
      {{ installing ? "Kuruluyor…" : "Yükle ve yeniden başlat" }}
    </button>
  </section>
</template>

<style scoped>
.update {
  display: flex;
  align-items: center;
  gap: 14px;
  padding: 14px 16px;
  border-radius: 12px;
  background: var(--bg-surface);
  box-shadow: 0 0 0 1px color-mix(in srgb, var(--accent) 35%, transparent), var(--shadow-card);
}
.update__icon {
  display: grid;
  place-items: center;
  width: 38px;
  height: 38px;
  flex-shrink: 0;
  border-radius: 10px;
  color: var(--accent);
  background: color-mix(in srgb, var(--accent) 12%, transparent);
}
.update__text { flex: 1; min-width: 0; }
.update__text p { margin-top: 3px; font-size: 13px; color: var(--text-secondary); }
.update__error { color: var(--red) !important; }
</style>
