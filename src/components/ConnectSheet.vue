<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import { protocolTile } from "../api";
import { explainError, type FlowSession } from "../composables/useConnectFlow";
import { useVpn } from "../composables/useVpn";
import Icon from "./Icon.vue";
import PromptPane from "./PromptPane.vue";

const props = defineProps<{ session: FlowSession }>();

const LOG_TAIL = 200;

const { profiles, flow, connect, logs } = useVpn();

// Log pencerenin içinde açılır; pencereyi kapatmaz
const logOpen = ref(false);
const logBox = ref<HTMLElement | null>(null);
const logTail = computed(() => logs.value.slice(-LOG_TAIL));
watch([logOpen, () => logs.value.length], async () => {
  await nextTick();
  logBox.value?.scrollTo({ top: logBox.value.scrollHeight });
});

const profile = computed(() => profiles.value.find((p) => p.id === props.session.profileId) ?? null);
const tile = computed(() => protocolTile(profile.value?.protocol ?? ""));
const failed = computed(() => props.session.phase === "failed");
const succeeded = computed(() => props.session.phase === "connected");

const title = computed(() => {
  if (succeeded.value) return "Bağlandı";
  if (failed.value) return "Bağlanamadı";
  if (props.session.prompt) return "Bilgi gerekiyor";
  return "Bağlanıyor…";
});

function retry() {
  if (profile.value) void connect(profile.value);
}

/** Pencereyi kapatmak bağlantıyı iptal etmez; arka planda sürer */
function hideOrClose() {
  if (failed.value || succeeded.value) flow.close();
  else flow.setVisible(false);
}

function onKey(e: KeyboardEvent) {
  if (e.key === "Escape") hideOrClose();
}
onMounted(() => window.addEventListener("keydown", onKey));
onUnmounted(() => window.removeEventListener("keydown", onKey));
</script>

<template>
  <div class="backdrop" @click.self="hideOrClose">
    <section class="sheet connect" role="dialog" aria-modal="true" :aria-label="title" :data-phase="session.phase">
      <header class="connect__head">
        <div class="tile" :style="{ background: tile.color }">{{ tile.short }}</div>
        <div class="connect__who">
          <h2>{{ profile?.name ?? "VPN" }}</h2>
          <p class="mono muted">{{ profile?.server }}</p>
        </div>
        <span class="connect__badge" :data-phase="session.phase">
          <span v-if="session.phase === 'auth' || session.phase === 'tunnel'" class="spinner" />
          <Icon v-else-if="succeeded" name="check" :size="13" />
          <Icon v-else name="alert" :size="13" />
          {{ title }}
        </span>
        <button type="button" class="icon-btn" title="Gizle (Esc)" @click="hideOrClose">
          <Icon :name="failed || succeeded ? 'x' : 'minus'" :size="15" />
        </button>
      </header>

      <ol class="steps">
        <li v-for="step in session.steps" :key="step.key" class="step" :data-done="step.done" :data-key="step.key">
          <span class="step__mark">
            <Icon v-if="step.done" name="check" :size="12" />
            <span v-else-if="!failed" class="spinner step__spin" />
            <Icon v-else name="x" :size="12" />
          </span>
          <span class="step__label">{{ step.label }}</span>
          <span v-if="step.detail" class="step__detail mono">{{ step.detail }}</span>
        </li>
      </ol>

      <PromptPane
        v-if="session.prompt"
        :key="session.prompt.text"
        class="connect__prompt"
        :prompt="session.prompt"
        @answer="(v, d) => flow.answer(v, d)"
      />

      <div v-if="logOpen" ref="logBox" class="connect__log selectable">
        <div v-for="l in logTail" :key="l.key" :data-source="l.source">{{ l.text }}</div>
      </div>

      <div v-if="failed && session.error" class="connect__error">
        <Icon name="alert" :size="18" />
        <div>
          <strong>{{ explainError(session.error) }}</strong>
          <p class="mono selectable">{{ session.error }}</p>
        </div>
      </div>

      <footer class="connect__foot">
        <template v-if="failed">
          <button type="button" class="btn btn--quiet" :aria-pressed="logOpen" @click="logOpen = !logOpen">
            <Icon name="terminal" :size="14" /> {{ logOpen ? "Logu gizle" : "Log" }}
          </button>
          <span class="connect__spacer" />
          <button type="button" class="btn" @click="flow.close()">Kapat</button>
          <button type="button" class="btn btn--primary" @click="retry">Tekrar dene</button>
        </template>
        <template v-else-if="succeeded">
          <span class="connect__spacer" />
          <button type="button" class="btn btn--primary" @click="flow.close()">Tamam</button>
        </template>
        <template v-else>
          <button type="button" class="btn btn--quiet" :aria-pressed="logOpen" @click="logOpen = !logOpen">
            <Icon name="terminal" :size="14" /> {{ logOpen ? "Logu gizle" : "Log" }}
          </button>
          <span class="connect__spacer" />
          <button type="button" class="btn" @click="flow.cancel()">İptal</button>
        </template>
      </footer>
    </section>
  </div>
</template>

<style scoped>
.connect { width: min(500px, 100%); display: flex; flex-direction: column; }
.connect__head {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 18px 16px 14px 20px;
}
.connect__who { flex: 1; min-width: 0; }
.connect__who h2 { font-size: 16px; font-weight: 600; letter-spacing: -0.01em; }
.connect__who p { margin-top: 2px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }

.connect__badge {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 26px;
  padding: 0 10px;
  border-radius: 999px;
  font-size: 12.5px;
  font-weight: 600;
  color: #9a6a00;
  background: color-mix(in srgb, var(--yellow) 14%, transparent);
}
.connect__badge .spinner { width: 11px; height: 11px; border-width: 1.5px; }
.connect__badge[data-phase="connected"] { color: #0b8a50; background: color-mix(in srgb, var(--green) 14%, transparent); }
.connect__badge[data-phase="failed"] { color: var(--red); background: color-mix(in srgb, var(--red) 11%, transparent); }

/* Zaman çizelgesi */
.steps {
  position: relative;
  display: flex;
  flex-direction: column;
  gap: 2px;
  margin: 0;
  padding: 4px 20px 14px;
  list-style: none;
}
.step {
  position: relative;
  display: flex;
  align-items: center;
  gap: 12px;
  min-height: 32px;
  animation: step-in 280ms var(--ease-spring);
}
/* Adımlar arası dikey çizgi */
.step:not(:last-child)::after {
  content: "";
  position: absolute;
  left: 10px;
  top: 26px;
  bottom: -8px;
  width: 1.5px;
  background: var(--air-selected);
}
.step__mark {
  position: relative;
  z-index: 1;
  display: grid;
  place-items: center;
  width: 21px;
  height: 21px;
  flex-shrink: 0;
  border-radius: 50%;
  color: var(--accent);
  background: color-mix(in srgb, var(--accent) 10%, var(--bg-surface));
}
.step[data-done="true"] .step__mark { color: #fff; background: var(--green); }
.connect[data-phase="failed"] .step[data-done="false"] .step__mark { color: #fff; background: var(--red); }
.step__spin { width: 11px; height: 11px; border-width: 1.5px; }
.step__label { font-size: 14px; color: var(--text-primary); }
.step[data-done="true"] .step__label { color: var(--text-secondary); }
.step[data-done="false"] .step__label { font-weight: 600; }
.step__detail {
  margin-left: auto;
  max-width: 50%;
  padding: 2px 8px;
  border-radius: 6px;
  font-size: 11.5px;
  color: var(--text-secondary);
  background: var(--air-field);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.step[data-key="connected"] .step__label { color: #0b8a50; font-weight: 600; }
.connect[data-phase="connected"] .step[data-key="connected"] .step__mark { animation: pop 420ms var(--ease-spring); }

.connect__prompt { margin: 0 20px 14px; }

.connect__log {
  max-height: 200px;
  overflow: auto;
  margin: 0 20px 14px;
  padding: 10px 12px;
  border-radius: 10px;
  font-family: var(--font-mono);
  font-size: 11px;
  line-height: 1.55;
  color: var(--text-secondary);
  background: var(--bg-secondary);
  box-shadow: inset 0 0 0 0.5px var(--border-default);
  white-space: pre-wrap;
  word-break: break-all;
}
.connect__log [data-source="auth"] { color: #2b4f9e; }

.connect__error {
  display: flex;
  gap: 12px;
  margin: 0 20px 14px;
  padding: 12px 14px;
  border-radius: 10px;
  color: var(--red);
  background: color-mix(in srgb, var(--red) 8%, transparent);
  animation: step-in 260ms var(--ease-spring);
}
.connect__error strong { display: block; color: var(--text-primary); font-size: 13.5px; line-height: 1.4; }
.connect__error p { margin-top: 6px; color: var(--text-secondary); font-size: 11.5px; word-break: break-word; }

.connect__foot {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 12px 16px;
  border-top: 0.5px solid var(--border-default);
  background: var(--bg-secondary);
}
.connect__spacer { flex: 1; }

@keyframes step-in { from { opacity: 0; transform: translateY(4px); } }
@keyframes pop { 0% { transform: scale(0.6); } 100% { transform: scale(1); } }
</style>
