<script setup lang="ts">
import { computed, onUnmounted, ref } from "vue";
import { api, protocolLabel, protocolTile, type Profile } from "../api";
import { useVpn } from "../composables/useVpn";
import Icon from "./Icon.vue";

const props = defineProps<{ profile: Profile }>();
const emit = defineEmits<{ (e: "edit", p: Profile): void }>();

const CONFIRM_MS = 3000;

const { status, canConnect, stateOf, duration, connect, disconnect, reloadProfiles, flow, showToast, healthOf } = useVpn();
const health = computed(() => healthOf(props.profile));

const state = computed(() => stateOf(props.profile));
const tile = computed(() => protocolTile(props.profile.protocol));
const busy = computed(() => ["authenticating", "connecting", "disconnecting"].includes(state.value));
const otherConnected = computed(
  () => status.value?.state === "connected" && status.value.profile_id !== props.profile.id,
);
const sessionHidden = computed(
  () => flow.session.value?.profileId === props.profile.id && !flow.session.value.visible,
);

const subtitle = computed(() => {
  const p = props.profile;
  return [p.server, p.username].filter(Boolean).join(" · ");
});

const stateLine = computed(() => {
  switch (state.value) {
    case "connected": {
      const base = `Bağlı · ${duration(status.value?.connected_since ?? null)}`;
      const h = health.value;
      if (!h) return base;
      return h.ok ? `${base} · ${h.latency_ms?.toFixed(0) ?? "?"} ms` : `${base} · ${h.host} yanıt vermiyor`;
    }
    case "authenticating":
      return flow.session.value?.prompt ? "Cevabını bekliyor" : "Kimlik doğrulanıyor…";
    case "connecting":
      return "Tünel kuruluyor…";
    case "disconnecting":
      return "Kopuyor…";
    case "failed":
      return "Son deneme başarısız";
    default:
      return protocolLabel(props.profile.protocol);
  }
});

// Silme: ikinci tıkta onay (native confirm yerine)
const confirmDelete = ref(false);
let confirmTimer: number | undefined;
async function onDelete() {
  if (!confirmDelete.value) {
    confirmDelete.value = true;
    confirmTimer = window.setTimeout(() => (confirmDelete.value = false), CONFIRM_MS);
    return;
  }
  clearTimeout(confirmTimer);
  try {
    await api.deleteProfile(props.profile.id);
    await reloadProfiles();
  } catch (e) {
    showToast(String(e));
  }
}
onUnmounted(() => clearTimeout(confirmTimer));
</script>

<template>
  <article class="card" :data-state="state">
    <div class="tile" :style="{ background: tile.color }">
      {{ tile.short }}
      <span class="card__dot" :data-state="state" />
    </div>

    <div class="card__text">
      <h3 class="card__title">{{ profile.name }}</h3>
      <p class="card__sub mono">{{ subtitle }}</p>
      <p class="card__state" :data-state="state" :data-health="health ? (health.ok ? 'ok' : 'bad') : null">
        <span v-if="busy" class="spinner card__spin" />
        {{ stateLine }}
        <button v-if="sessionHidden" type="button" class="btn btn--link card__reopen" @click="flow.setVisible(true)">
          Göster
        </button>
      </p>
    </div>

    <div class="card__tools">
      <button type="button" class="icon-btn" title="Düzenle" @click="emit('edit', profile)">
        <Icon name="pencil" :size="14" />
      </button>
      <button
        type="button"
        class="icon-btn card__delete"
        :class="{ 'is-confirm': confirmDelete }"
        :title="confirmDelete ? 'Silmek için tekrar tıkla' : 'Sil'"
        @click="onDelete"
      >
        <Icon name="trash" :size="14" />
        <span v-if="confirmDelete">Sil?</span>
      </button>
    </div>

    <button
      v-if="state === 'connected' || state === 'connecting' || state === 'disconnecting'"
      type="button"
      class="btn btn--danger card__action"
      :disabled="state === 'disconnecting'"
      @click="disconnect"
    >
      Kopar
    </button>
    <button
      v-else
      type="button"
      class="btn btn--primary card__action"
      :disabled="!canConnect"
      @click="connect(profile)"
    >
      {{ otherConnected ? "Geçiş yap" : "Bağlan" }}
    </button>
  </article>
</template>

<style scoped>
.card {
  position: relative;
  display: flex;
  align-items: center;
  gap: 14px;
  min-width: 0;
  padding: 14px 14px 14px 14px;
  border-radius: 12px;
  background: var(--bg-surface);
  box-shadow: var(--shadow-card);
  transition: box-shadow 160ms var(--ease-out), transform 160ms var(--ease-out);
}
.card:hover { box-shadow: var(--shadow-card-hover); transform: translateY(-1px); }
.card[data-state="connected"] {
  box-shadow: 0 0 0 1.5px color-mix(in srgb, var(--green) 55%, transparent), 0 6px 18px rgba(18, 183, 106, 0.12);
}

.card__dot {
  position: absolute;
  right: -2px;
  bottom: -2px;
  width: 11px;
  height: 11px;
  border-radius: 50%;
  background: color-mix(in srgb, var(--text-muted) 55%, var(--bg-surface));
  box-shadow: 0 0 0 2px var(--bg-surface);
}
.card__dot[data-state="connected"] {
  background: var(--green);
  box-shadow: 0 0 0 2px var(--bg-surface), 0 0 0 3.5px color-mix(in srgb, var(--green) 45%, transparent);
}
.card__dot[data-state="authenticating"],
.card__dot[data-state="connecting"],
.card__dot[data-state="disconnecting"] { background: var(--yellow); animation: pulse-dot 1.4s ease-in-out infinite; }
.card__dot[data-state="failed"] { background: var(--red); }

.card__text { display: flex; flex-direction: column; gap: 2px; min-width: 0; flex: 1; }
.card__title { font-size: 15px; font-weight: 600; letter-spacing: -0.01em; }
.card__sub,
.card__state { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.card__sub { color: var(--text-muted); font-size: 12px; }
.card__state {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-top: 3px;
  font-size: 12.5px;
  color: var(--text-secondary);
}
.card__state[data-state="connected"] { color: var(--green); font-weight: 500; }
.card__state[data-state="failed"],
.card__state[data-health="bad"] { color: var(--red); }
.card__state[data-state="authenticating"],
.card__state[data-state="connecting"] { color: #b27c00; }
.card__spin { width: 11px; height: 11px; border-width: 1.5px; }
.card__reopen { font-size: 12.5px; }

.card__tools {
  display: flex;
  gap: 2px;
  opacity: 0;
  transition: opacity var(--dur-fast);
}
.card:hover .card__tools,
.card__tools:focus-within { opacity: 1; }
.card__delete.is-confirm {
  width: auto;
  gap: 5px;
  padding: 0 9px;
  color: var(--red);
  background: color-mix(in srgb, var(--red) 10%, transparent);
  font-size: 12.5px;
  font-weight: 600;
}
.card__delete.is-confirm ~ *,
.card__tools:has(.is-confirm) { opacity: 1; }
.card__action { min-width: 92px; }
</style>
