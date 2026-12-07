<script setup lang="ts">
import { computed, nextTick, onMounted, ref } from "vue";
import type { Prompt } from "../api";
import { SECOND_FACTOR } from "../composables/useConnectFlow";
import Icon from "./Icon.vue";

const props = defineProps<{ prompt: Prompt }>();
const emit = defineEmits<{ (e: "answer", value: string, detail?: string): void }>();

const OTP_LENGTH = 6;

const value = ref("");
const inputEl = ref<HTMLInputElement | null>(null);
const firstOption = ref<HTMLButtonElement[]>([]);
const showDetails = ref(false);

const kind = computed(() => {
  const p = props.prompt;
  if (/to accept/i.test(p.text)) return "cert";
  if (p.options.length) return "choice";
  if (SECOND_FACTOR.test(p.text) || (p.secret && !/password/i.test(p.text))) return "otp";
  return "text";
});

/** openconnect'in iki nokta ile biten etiketini sadeleştirir */
const label = computed(() => {
  if (kind.value === "otp") return "Doğrulama kodu";
  if (/^password:?$/i.test(props.prompt.text.trim())) return "Şifre";
  if (/^user(name)?:?$/i.test(props.prompt.text.trim())) return "Kullanıcı adı";
  return props.prompt.text.replace(/:\s*$/, "");
});
const hint = computed(() => {
  const ctx = props.prompt.context.filter((l) => !/^(SSL|Connected to|Got HTTP|E \d{4}:)/.test(l));
  return ctx[ctx.length - 1] ?? "";
});

function submit() {
  const v = value.value.trim();
  if (!v && kind.value !== "text") return;
  emit("answer", v, kind.value === "otp" ? "Gönderildi" : props.prompt.secret ? undefined : v);
}

function onOtpInput() {
  // Yapıştırılan boşlukları temizle; 6 hane tamamlanınca otomatik gönder
  value.value = value.value.replace(/\s+/g, "");
  if (/^\d+$/.test(value.value) && value.value.length === OTP_LENGTH) submit();
}

onMounted(async () => {
  await nextTick();
  if (kind.value === "choice") firstOption.value[0]?.focus();
  else inputEl.value?.focus();
});
</script>

<template>
  <div class="pane" :data-kind="kind">
    <!-- Sertifika onayı -->
    <template v-if="kind === 'cert'">
      <div class="pane__callout">
        <Icon name="shield" :size="18" />
        <div>
          <strong>Sunucu sertifikası doğrulanamadı</strong>
          <p>
            Sertifika güvenilir bir otoriteden imzalanmamış. IP adresiyle bağlanılan FortiGate'lerde bu normaldir.
            Güvenirsen parmak izi profile kaydedilir, bir dahaki sefere sorulmaz. Sertifika değişirse bağlantı reddedilir.
          </p>
        </div>
      </div>
      <button type="button" class="btn btn--link pane__details-toggle" @click="showDetails = !showDetails">
        {{ showDetails ? "Ayrıntıları gizle" : "Ayrıntıları göster" }}
      </button>
      <pre v-if="showDetails" class="pane__context">{{ prompt.context.join("\n") }}</pre>
      <div class="pane__actions">
        <button type="button" class="btn" @click="emit('answer', 'no')">Reddet</button>
        <button type="button" class="btn btn--primary" @click="emit('answer', 'yes', 'Güvenildi')">Güven ve devam et</button>
      </div>
    </template>

    <!-- Seçim (Realm vb.) -->
    <template v-else-if="kind === 'choice'">
      <p class="pane__question">{{ label }} seç</p>
      <p v-if="hint" class="pane__hint">{{ hint }}</p>
      <div class="pane__options" role="listbox">
        <button
          v-for="option in prompt.options"
          :key="option"
          ref="firstOption"
          type="button"
          role="option"
          class="pane__option"
          @click="emit('answer', option, option)"
        >
          <span class="mono">{{ option }}</span>
          <Icon name="check" :size="14" class="pane__option-check" />
        </button>
      </div>
      <p class="pane__note">Seçimin bağlantı başarılı olursa profile kaydedilir.</p>
    </template>

    <!-- Tek kullanımlık kod -->
    <form v-else-if="kind === 'otp'" @submit.prevent="submit">
      <p class="pane__question">{{ label }}</p>
      <p class="pane__hint">Authenticator uygulamandaki kodu gir. {{ OTP_LENGTH }} hane tamamlanınca otomatik gönderilir.</p>
      <input
        ref="inputEl"
        v-model="value"
        class="input pane__otp"
        inputmode="numeric"
        autocomplete="one-time-code"
        placeholder="••••••"
        :maxlength="16"
        @input="onOtpInput"
      />
      <div class="pane__actions">
        <button type="submit" class="btn btn--primary" :disabled="!value.trim()">Gönder</button>
      </div>
    </form>

    <!-- Serbest metin / şifre -->
    <form v-else @submit.prevent="submit">
      <p class="pane__question">{{ label }}</p>
      <p v-if="hint" class="pane__hint">{{ hint }}</p>
      <input
        ref="inputEl"
        v-model="value"
        class="input"
        :type="prompt.secret || /password/i.test(prompt.text) ? 'password' : 'text'"
        autocomplete="off"
        spellcheck="false"
      />
      <div class="pane__actions">
        <button type="submit" class="btn btn--primary">Gönder</button>
      </div>
    </form>
  </div>
</template>

<style scoped>
.pane {
  display: flex;
  flex-direction: column;
  gap: 10px;
  padding: 16px;
  border-radius: 12px;
  background: var(--bg-secondary);
  box-shadow: inset 0 0 0 0.5px var(--border-default);
  animation: pane-in 260ms var(--ease-spring);
}
.pane form { display: flex; flex-direction: column; gap: 10px; }
.pane__question { font-size: 15px; font-weight: 600; }
.pane__hint { margin-top: -6px; font-size: 13px; color: var(--text-secondary); }
.pane__note { font-size: 12px; color: var(--text-muted); }
.pane__actions { display: flex; justify-content: flex-end; gap: 8px; margin-top: 2px; }

.pane__options { display: flex; flex-direction: column; gap: 6px; }
.pane__option {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  min-height: 42px;
  padding: 0 14px;
  border: none;
  border-radius: 10px;
  background: var(--bg-surface);
  box-shadow: 0 0 0 0.5px var(--border-default), 0 1px 2px rgba(15, 25, 45, 0.04);
  color: var(--text-primary);
  font: inherit;
  text-align: left;
  cursor: pointer;
  transition: box-shadow var(--dur-fast), transform 120ms var(--ease-out);
}
.pane__option .mono { font-size: 13px; }
.pane__option:hover,
.pane__option:focus-visible {
  outline: none;
  box-shadow: 0 0 0 1.5px var(--accent), 0 0 0 5px var(--accent-glow);
}
.pane__option:active { transform: scale(0.985); }
.pane__option-check { color: var(--accent); opacity: 0; transition: opacity var(--dur-fast); }
.pane__option:hover .pane__option-check,
.pane__option:focus-visible .pane__option-check { opacity: 1; }

.pane__otp {
  height: 54px;
  font-family: var(--font-mono);
  font-size: 26px;
  letter-spacing: 0.4em;
  text-align: center;
}

.pane__callout {
  display: flex;
  gap: 12px;
  padding: 12px;
  border-radius: 10px;
  color: #8a5a00;
  background: color-mix(in srgb, var(--yellow) 12%, transparent);
}
.pane__callout strong { display: block; margin-bottom: 4px; color: var(--text-primary); }
.pane__callout p { font-size: 13px; line-height: 1.45; color: var(--text-secondary); }
.pane__details-toggle { align-self: flex-start; font-size: 13px; }
.pane__context {
  max-height: 140px;
  overflow: auto;
  margin: 0;
  padding: 10px;
  border-radius: 8px;
  background: var(--air-field);
  white-space: pre-wrap;
  word-break: break-all;
}

@keyframes pane-in { from { opacity: 0; transform: translateY(6px) scale(0.98); } }
</style>
