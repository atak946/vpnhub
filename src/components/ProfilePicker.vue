<script setup lang="ts">
import { computed, nextTick, onMounted, ref } from "vue";
import { protocolTile, type Profile } from "../api";
import { useVpn } from "../composables/useVpn";
import Icon from "./Icon.vue";

const SEARCH_THRESHOLD = 6; // Bu sayıdan fazla profilde arama alanı çıkar

const props = defineProps<{ profiles: Profile[]; selectedId: string | null }>();
const emit = defineEmits<{ pick: [id: string]; close: [] }>();

const { stateOf } = useVpn();
const root = ref<HTMLElement | null>(null);
const query = ref("");
const searchable = computed(() => props.profiles.length > SEARCH_THRESHOLD);
const filtered = computed(() => {
  const q = query.value.trim().toLocaleLowerCase("tr");
  if (!q) return props.profiles;
  return props.profiles.filter((p) => `${p.name} ${p.server}`.toLocaleLowerCase("tr").includes(q));
});

const options = () => Array.from(root.value?.querySelectorAll<HTMLElement>(".picker__item") ?? []);

function move(step: number) {
  const items = options();
  if (!items.length) return;
  const current = items.indexOf(document.activeElement as HTMLElement);
  const next = current < 0 ? (step > 0 ? 0 : items.length - 1) : (current + step + items.length) % items.length;
  items[next].focus();
}

function pickFirst() {
  const first = filtered.value[0];
  if (first) emit("pick", first.id);
}

onMounted(async () => {
  await nextTick();
  const selected = root.value?.querySelector<HTMLElement>('.picker__item[aria-current="true"]');
  selected?.scrollIntoView({ block: "nearest" });
  const search = root.value?.querySelector<HTMLElement>(".picker__search");
  (search ?? selected ?? options()[0])?.focus({ preventScroll: true });
});
</script>

<template>
  <div
    ref="root"
    class="picker"
    @keydown.down.prevent="move(1)"
    @keydown.up.prevent="move(-1)"
    @keydown.esc.prevent.stop="emit('close')"
  >
    <input
      v-if="searchable"
      v-model="query"
      class="input picker__search"
      type="text"
      placeholder="Profil ara"
      aria-label="Profil ara"
      spellcheck="false"
      @keydown.enter.prevent="pickFirst"
    />
    <ul class="picker__list" aria-label="Profiller">
      <li v-for="p in filtered" :key="p.id">
        <button type="button" class="picker__item" :aria-current="p.id === selectedId" @click="emit('pick', p.id)">
          <span class="tile picker__tile" :style="{ background: protocolTile(p.protocol).color }">
            {{ protocolTile(p.protocol).short }}
          </span>
          <span class="picker__text">
            <span class="picker__name">{{ p.name }}</span>
            <span class="picker__server">{{ p.server }}</span>
          </span>
          <span v-if="stateOf(p) === 'connected'" class="picker__on">Bağlı</span>
          <Icon v-if="p.id === selectedId" name="check" :size="15" class="picker__check" />
        </button>
      </li>
    </ul>
    <p v-if="!filtered.length" class="picker__empty">Eşleşen profil yok</p>
  </div>
</template>

<style scoped>
.picker {
  position: absolute;
  inset: 0;
  z-index: 1;
  display: flex;
  flex-direction: column;
  gap: 8px;
  background: var(--bg-secondary);
}
.picker__search { flex-shrink: 0; }
.picker__list {
  flex: 1;
  min-height: 0;
  margin: 0;
  padding: 4px;
  overflow-y: auto;
  list-style: none;
  border-radius: 12px;
  background: var(--bg-surface);
  box-shadow: var(--shadow-card);
}
.picker__item {
  display: flex;
  align-items: center;
  gap: 10px;
  width: 100%;
  min-height: 46px;
  padding: 6px 10px 6px 8px;
  border: none;
  border-radius: 9px;
  background: transparent;
  color: var(--text-primary);
  font: inherit;
  text-align: left;
  cursor: pointer;
}
.picker__item:hover { background: var(--hover); }
.picker__item:active { background: var(--pressed); }
.picker__item:focus-visible { outline: 1.5px solid var(--accent); outline-offset: -1.5px; }
.picker__tile { width: 30px; height: 30px; border-radius: 8px; font-size: 11px; }
.picker__text { display: flex; flex: 1; flex-direction: column; min-width: 0; }
.picker__name,
.picker__server { overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
.picker__name { font-size: 13.5px; font-weight: 550; }
.picker__server { font-size: 11.5px; color: var(--text-secondary); }
.picker__on { font-size: 12px; font-weight: 600; color: #0b8a50; }
.picker__check { flex-shrink: 0; color: var(--accent); }
.picker__empty { position: absolute; inset: auto 0 45%; text-align: center; font-size: 13px; color: var(--text-secondary); }
</style>
