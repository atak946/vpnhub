<script setup lang="ts">
import { onUnmounted, ref } from "vue";
import type { SshTunnel, SshTunnelState } from "../api";
import { useSshTunnels } from "../composables/useSshTunnels";
import { useVpn } from "../composables/useVpn";
import Icon from "./Icon.vue";

const emit = defineEmits<{ (e: "add"): void; (e: "edit", t: SshTunnel): void }>();

const CONFIRM_MS = 3000;

const { tunnels, loadError, stateOf, isOpen, phaseText, toggle, remove } = useSshTunnels();
const { duration } = useVpn();

/** Silmek için ikinci tık beklenen tünel */
const confirming = ref<string | null>(null);
let confirmTimer: number | undefined;
onUnmounted(() => clearTimeout(confirmTimer));

function onDelete(id: string) {
  clearTimeout(confirmTimer);
  if (confirming.value === id) {
    confirming.value = null;
    void remove(id);
    return;
  }
  confirming.value = id;
  confirmTimer = window.setTimeout(() => (confirming.value = null), CONFIRM_MS);
}

function address(t: SshTunnel): string {
  return `${t.username}@${t.host}${t.port === 22 ? "" : ` · port ${t.port}`}`;
}

function stateLine(s: SshTunnelState): string {
  return s.phase === "connected" ? `Bağlı · ${duration(s.since)}` : phaseText(s.phase);
}

function portError(s: SshTunnelState, port: number): string | null {
  return s.forwards.find((f) => f.local_port === port)?.error ?? null;
}
</script>

<template>
  <div class="head">
    <h2>SSH Tünelleri</h2>
    <span class="muted">VPN'den bağımsız · birden fazlası açık olabilir</span>
    <button v-if="tunnels.length" type="button" class="btn head__add" @click="emit('add')">
      <Icon name="plus" :size="14" /> Tünel
    </button>
  </div>

  <p v-if="loadError" class="load-error selectable" role="alert">{{ loadError }}</p>

  <div v-else-if="!tunnels.length" class="none">
    <strong>Henüz SSH tüneli yok</strong>
    <p>Sunucudaki bir veritabanına ya da servise bu bilgisayardaki bir porttan ulaş.</p>
    <button type="button" class="btn" @click="emit('add')"><Icon name="plus" :size="14" /> Tünel ekle</button>
  </div>

  <ul v-else class="list">
    <li v-for="t in tunnels" :key="t.id" class="row" :data-phase="stateOf(t.id).phase">
      <span class="row__dot" />
      <div class="row__text">
        <div class="row__top">
          <h3>{{ t.name }}</h3>
          <span class="row__state">{{ stateLine(stateOf(t.id)) }}</span>
        </div>
        <p class="row__address mono">{{ address(t) }}</p>
        <ul class="ports">
          <li v-for="f in t.forwards" :key="f.local_port">
            <span class="mono selectable">127.0.0.1:{{ f.local_port }} → {{ f.remote_host }}:{{ f.remote_port }}</span>
            <span v-if="f.label" class="muted">{{ f.label }}</span>
            <span v-if="portError(stateOf(t.id), f.local_port)" class="ports__error">
              <Icon name="alert" :size="12" /> {{ portError(stateOf(t.id), f.local_port) }}
            </span>
          </li>
        </ul>
        <p v-if="stateOf(t.id).message" class="row__message selectable">{{ stateOf(t.id).message }}</p>
      </div>
      <div class="row__tools">
        <button type="button" class="icon-btn" title="Düzenle" :aria-label="`${t.name}: düzenle`" @click="emit('edit', t)">
          <Icon name="pencil" :size="14" />
        </button>
        <button
          type="button"
          class="icon-btn"
          :class="{ 'is-confirm': confirming === t.id }"
          :title="confirming === t.id ? 'Silmek için tekrar tıkla' : 'Sil'"
          :aria-label="`${t.name}: ${confirming === t.id ? 'silmeyi onayla' : 'sil'}`"
          @click="onDelete(t.id)"
        >
          <Icon name="trash" :size="14" />
          <span v-if="confirming === t.id">Sil?</span>
        </button>
      </div>
      <button type="button" class="btn row__action" :class="isOpen(t.id) ? 'btn--danger' : 'btn--primary'" @click="toggle(t.id)">
        {{ isOpen(t.id) ? "Kes" : "Bağlan" }}
      </button>
    </li>
  </ul>
</template>

<style scoped>
.head { display: flex; align-items: center; gap: 10px; margin-top: 12px; }
.head h2 { font-size: 15px; font-weight: 600; }
.head span { font-size: 12.5px; }
.head__add { margin-left: auto; }

.none,
.list { border-radius: 12px; background: var(--bg-surface); box-shadow: var(--shadow-card); }
.none { display: flex; flex-direction: column; align-items: center; gap: 8px; padding: 26px 20px; text-align: center; }
.none p { font-size: 13px; color: var(--text-secondary); }

.load-error {
  padding: 10px 12px;
  border-radius: 8px;
  font-size: 13px;
  color: var(--red);
  background: color-mix(in srgb, var(--red) 8%, transparent);
}

.list { margin: 0; padding: 0; list-style: none; }
.row { display: flex; align-items: flex-start; gap: 12px; padding: 14px; }
.row + .row { border-top: 0.5px solid var(--border-subtle); }
.row__dot {
  flex-shrink: 0;
  width: 9px;
  height: 9px;
  margin-top: 6px;
  border-radius: 50%;
  background: color-mix(in srgb, var(--text-muted) 55%, var(--bg-surface));
}
.row[data-phase="connected"] .row__dot { background: var(--green); }
.row[data-phase="failed"] .row__dot { background: var(--red); }
.row[data-phase="connecting"] .row__dot,
.row[data-phase="reconnecting"] .row__dot { background: var(--yellow); animation: pulse-dot 1.4s ease-in-out infinite; }

.row__text { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 3px; }
.row__top { display: flex; align-items: baseline; gap: 8px; }
.row__top h3 { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 15px; font-weight: 600; }
.row__state { flex-shrink: 0; font-size: 12.5px; color: var(--text-secondary); }
.row[data-phase="connected"] .row__state { color: var(--green); font-weight: 500; }
.row[data-phase="failed"] .row__state { color: var(--red); }
.row__address { overflow: hidden; text-overflow: ellipsis; font-size: 12px; color: var(--text-muted); }
.row__message { margin-top: 3px; font-size: 12.5px; line-height: 1.45; color: var(--text-secondary); overflow-wrap: anywhere; }
.row[data-phase="failed"] .row__message { color: var(--red); }

.ports { display: flex; flex-direction: column; gap: 3px; margin: 4px 0 0; padding: 0; list-style: none; font-size: 12.5px; }
.ports li { display: flex; flex-wrap: wrap; align-items: center; gap: 2px 10px; }
.ports .mono { overflow-wrap: anywhere; }
.ports__error { display: inline-flex; align-items: center; gap: 4px; color: var(--red); }

.row__tools { display: flex; gap: 2px; }
.row__action { flex-shrink: 0; min-width: 78px; justify-content: center; }
.is-confirm {
  width: auto;
  gap: 5px;
  padding: 0 9px;
  color: var(--red);
  background: color-mix(in srgb, var(--red) 10%, transparent);
  font-size: 12.5px;
  font-weight: 600;
}
</style>
