<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import type { SshPromptEvent } from "../api";
import { useSshTunnels } from "../composables/useSshTunnels";
import { text } from "../platform";

const props = defineProps<{ event: SshPromptEvent }>();
const { answer } = useSshTunnels();

const value = ref("");
const input = ref<HTMLInputElement | null>(null);
const remember = ref(true);
const prompt = computed(() => props.event.prompt);
const secret = computed(() => prompt.value.kind === "password" || (prompt.value.kind === "question" && prompt.value.secret));
const title = computed(() => (prompt.value.kind === "host_key" ? "Bu sunucuya güveniyor musun?" : "Giriş gerekiyor"));

function submit() {
  answer(value.value, prompt.value.kind === "password" && remember.value);
}

/** Yakalama aşamasında: Esc alttaki düzenleme penceresini de kapatmasın */
function onKey(e: KeyboardEvent) {
  if (e.key !== "Escape") return;
  e.stopImmediatePropagation();
  answer(null, false);
}
onMounted(() => {
  window.addEventListener("keydown", onKey, true);
  // autofocus sayfada yalnızca ilk alan için çalışır
  input.value?.focus();
});
onUnmounted(() => window.removeEventListener("keydown", onKey, true));
</script>

<template>
  <div class="backdrop">
    <form class="sheet ask" role="dialog" aria-modal="true" :aria-label="title" @submit.prevent="submit">
      <header>
        <h2>{{ title }}</h2>
        <p class="muted">{{ event.tunnel_name }}</p>
      </header>

      <template v-if="prompt.kind === 'host_key'">
        <p>İlk kez bağlanıyorsun. Sunucunun parmak izi:</p>
        <code class="ask__key selectable">{{ prompt.fingerprint }}</code>
        <p class="muted">Sunucu yöneticisinin verdiğiyle aynıysa onayla. Parolan onaydan önce gönderilmez.</p>
      </template>

      <template v-else>
        <p v-if="prompt.kind === 'password' && prompt.retry" class="ask__error" role="alert">Parola kabul edilmedi.</p>
        <label class="field">
          <span class="field__label">{{ prompt.kind === "question" ? prompt.text : "Parola" }}</span>
          <input ref="input" v-model="value" class="input" :type="secret ? 'password' : 'text'" autocomplete="off" required />
        </label>
        <label v-if="prompt.kind === 'password'" class="ask__remember">
          <input v-model="remember" type="checkbox" /> {{ text.secretStoreTo }} kaydet
        </label>
      </template>

      <footer>
        <button type="button" class="btn" @click="answer(null, false)">Vazgeç</button>
        <button type="submit" class="btn btn--primary">
          {{ prompt.kind === "host_key" ? "Güven ve bağlan" : "Bağlan" }}
        </button>
      </footer>
    </form>
  </div>
</template>

<style scoped>
.ask { display: flex; flex-direction: column; gap: 14px; width: min(440px, 100%); padding: 20px; font-size: 13px; line-height: 1.5; }
.ask h2 { font-size: 16px; font-weight: 600; }
.ask__key { padding: 10px 12px; border-radius: 8px; font-size: 12px; overflow-wrap: anywhere; background: var(--bg-secondary); }
.ask__error { color: var(--red); }
.ask__remember { display: flex; align-items: center; gap: 8px; }
.ask footer { display: flex; justify-content: flex-end; gap: 8px; }
</style>
