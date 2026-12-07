import { onUnmounted, ref, watch, type Ref } from "vue";
import { api, type TunnelStats } from "../api";

const POLL_MS = 1000;
const UNITS = ["B", "KB", "MB", "GB", "TB"];

export function formatBytes(n: number): string {
  let v = n;
  let i = 0;
  while (v >= 1024 && i < UNITS.length - 1) {
    v /= 1024;
    i += 1;
  }
  return `${v >= 100 || i === 0 ? v.toFixed(0) : v.toFixed(1)} ${UNITS[i]}`;
}

/** Bağlıyken tünel arayüzünün IP'sini, toplam trafiğini ve anlık hızını takip eder */
export function useTunnelStats(active: Ref<boolean>) {
  const stats = ref<TunnelStats | null>(null);
  const rxRate = ref(0);
  const txRate = ref(0);
  let timer: number | undefined;
  let prev: { at: number; rx: number; tx: number } | null = null;

  async function sample() {
    try {
      const s = await api.tunnelStats();
      const at = performance.now();
      if (s && prev) {
        const dt = (at - prev.at) / 1000;
        rxRate.value = dt > 0 ? Math.max(0, (s.rx_bytes - prev.rx) / dt) : 0;
        txRate.value = dt > 0 ? Math.max(0, (s.tx_bytes - prev.tx) / dt) : 0;
      }
      prev = s ? { at, rx: s.rx_bytes, tx: s.tx_bytes } : null;
      stats.value = s;
    } catch {
      stats.value = null;
    }
  }

  function stop() {
    clearInterval(timer);
    timer = undefined;
    prev = null;
    stats.value = null;
    rxRate.value = 0;
    txRate.value = 0;
  }

  watch(
    active,
    (on) => {
      stop();
      if (!on) return;
      void sample();
      timer = window.setInterval(sample, POLL_MS);
    },
    { immediate: true },
  );
  onUnmounted(stop);

  return { stats, rxRate, txRate };
}
