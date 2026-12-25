<script setup lang="ts">
import { onMounted } from "vue";
import { useSshTunnels } from "../composables/useSshTunnels";

const { tunnels, stateOf, isOpen, phaseText, toggle, start } = useSshTunnels();
onMounted(() => void start());
</script>

<template>
  <section v-if="tunnels.length" class="ssh">
    <h2>SSH Tünelleri</h2>
    <ul>
      <li v-for="t in tunnels" :key="t.id" :data-phase="stateOf(t.id).phase">
        <span class="ssh__dot" />
        <span class="ssh__name" :title="stateOf(t.id).message ?? undefined">{{ t.name }}</span>
        <span class="ssh__state">{{ phaseText(stateOf(t.id).phase) }}</span>
        <button type="button" class="btn ssh__toggle" :aria-label="`${t.name}: ${isOpen(t.id) ? 'kes' : 'bağlan'}`" @click="toggle(t.id)">
          {{ isOpen(t.id) ? "Kes" : "Bağlan" }}
        </button>
      </li>
    </ul>
  </section>
</template>

<style scoped>
.ssh { padding-top: 12px; border-top: 0.5px solid var(--border-default); }
.ssh h2 { margin-bottom: 6px; font-size: 12px; font-weight: 600; color: var(--text-secondary); }
/* Beş satırdan sonrası kendi içinde kayar: panel ekrandan taşmasın */
.ssh ul { max-height: 180px; margin: 0; padding: 0; overflow-y: auto; list-style: none; }
.ssh li { display: flex; align-items: center; gap: 8px; height: 36px; font-size: 13px; }
.ssh__dot {
  flex-shrink: 0;
  width: 8px;
  height: 8px;
  border-radius: 50%;
  background: color-mix(in srgb, var(--text-muted) 55%, var(--bg-surface));
}
li[data-phase="connected"] .ssh__dot { background: var(--green); }
li[data-phase="failed"] .ssh__dot { background: var(--red); }
li[data-phase="connecting"] .ssh__dot,
li[data-phase="reconnecting"] .ssh__dot { background: var(--yellow); animation: pulse-dot 1.4s ease-in-out infinite; }
.ssh__name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.ssh__state { flex-shrink: 0; font-size: 12px; color: var(--text-muted); }
.ssh__toggle { flex-shrink: 0; min-width: 66px; height: 28px; padding: 0 10px; justify-content: center; font-size: 12.5px; }
</style>
