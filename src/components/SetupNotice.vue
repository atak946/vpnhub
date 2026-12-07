<script setup lang="ts">
import { ref } from "vue";
import { api } from "../api";
import { useVpn } from "../composables/useVpn";
import Icon from "./Icon.vue";
import { isWindows } from "../platform";

const CONFIRM_MS = 3000;

const { env, refreshEnv, showToast } = useVpn();

const activating = ref(false);
const checking = ref(false);
const removing = ref(false);
const confirmRemove = ref(false);

async function activate() {
  activating.value = true;
  try {
    const state = await api.activateExtension();
    if (state === "enabled") showToast("Ağ uzantısı etkin.");
  } catch (e) {
    showToast(String(e));
  } finally {
    activating.value = false;
    await refreshEnv();
  }
}

async function recheck() {
  checking.value = true;
  try {
    await refreshEnv();
  } finally {
    checking.value = false;
  }
}

/** Eski root helper'ı kaldır (ikinci tıkta onay; yönetici şifresi istenir) */
async function removeLegacy() {
  if (!confirmRemove.value) {
    confirmRemove.value = true;
    window.setTimeout(() => (confirmRemove.value = false), CONFIRM_MS);
    return;
  }
  confirmRemove.value = false;
  removing.value = true;
  try {
    await api.removeLegacyHelper();
    showToast("Eski yardımcı servis kaldırıldı.");
  } catch (e) {
    showToast(String(e));
  } finally {
    removing.value = false;
    await refreshEnv();
  }
}
</script>

<template>
  <template v-if="env">
    <!-- Windows: tünel, kurulumla gelen VPN Hub hizmetinde çalışır -->
    <section v-if="isWindows && (!env.tunnelctl || env.extension !== 'enabled')" class="notice" data-tone="bad">
      <div class="notice__icon"><Icon name="alert" :size="18" /></div>
      <div class="notice__text">
        <strong>VPN Hub hizmeti çalışmıyor</strong>
        <p>
          Tünel, kurulumla gelen VPN Hub hizmetinde (Windows servisi) çalışır. Hizmet yoksa ya da durmuşsa uygulamayı
          yeniden kur; kurulum hizmeti yeniden başlatır.
        </p>
      </div>
      <button type="button" class="btn" :disabled="checking" @click="recheck">
        <span v-if="checking" class="spinner" />
        Tekrar kontrol et
      </button>
    </section>

    <template v-else-if="!isWindows">
    <section v-if="!env.tunnelctl" class="notice" data-tone="bad">
      <div class="notice__icon"><Icon name="alert" :size="18" /></div>
      <div class="notice__text">
        <strong>VPN Hub /Applications klasörüne kurulu olmalı</strong>
        <p>
          Tünel macOS ağ uzantısıyla kurulur; uzantı sadece /Applications'taki uygulamadan etkinleştirilebilir.
          Uygulamayı Uygulamalar klasörüne taşıyıp yeniden aç.
        </p>
      </div>
    </section>

    <section v-else-if="env.extension === 'waiting_approval'" class="notice">
      <div class="notice__icon"><Icon name="shield" :size="18" /></div>
      <div class="notice__text">
        <strong>Ağ uzantısı onayını bekliyor</strong>
        <p>
          Sistem Ayarları › Genel › Giriş Öğeleri ve Uzantılar › <b>Ağ Uzantıları</b> bölümünde VPN Hub'ı aç.
          Bu onay bir kez verilir.
        </p>
      </div>
      <button type="button" class="btn" :disabled="checking" @click="recheck">
        <span v-if="checking" class="spinner" />
        Tekrar kontrol et
      </button>
    </section>

    <section v-else-if="env.extension !== 'enabled'" class="notice">
      <div class="notice__icon"><Icon name="shield" :size="18" /></div>
      <div class="notice__text">
        <strong>Ağ uzantısını etkinleştir</strong>
        <p>
          VPN tüneli root yetkisi olmadan, macOS'un ağ uzantısıyla kurulur. Etkinleştirince Sistem Ayarları bir kez
          onay ister.
        </p>
      </div>
      <button type="button" class="btn btn--primary" :disabled="activating" @click="activate">
        <span v-if="activating" class="spinner" />
        {{ activating ? "Etkinleştiriliyor…" : "Etkinleştir" }}
      </button>
    </section>

    </template>

    <section v-if="env.legacy_helper_installed" class="notice">
      <div class="notice__icon"><Icon name="wrench" :size="18" /></div>
      <div class="notice__text">
        <strong>Eski yardımcı servis hâlâ kurulu</strong>
        <p>
          Önceki sürümün root olarak çalışan servisi artık kullanılmıyor. Kaldırmak için yönetici şifresi bir kez
          sorulur; açık eski bağlantı varsa kapanır.
        </p>
      </div>
      <button
        type="button"
        class="btn"
        :class="{ 'btn--danger': confirmRemove }"
        :disabled="removing"
        @click="removeLegacy"
      >
        <span v-if="removing" class="spinner" />
        {{ removing ? "Kaldırılıyor…" : confirmRemove ? "Emin misin?" : "Kaldır" }}
      </button>
    </section>
  </template>
</template>

<style scoped>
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
</style>
