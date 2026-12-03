import { onBeforeUnmount, ref } from 'vue';

export function useCopy(resetMs = 1500) {
  const copied = ref(false);
  let timer: number | undefined;

  onBeforeUnmount(() => window.clearTimeout(timer));

  const copy = (text: string) => {
    if (!text) return;
    navigator.clipboard?.writeText(text).catch(() => {
      // No clipboard access outside a secure context
    });
    copied.value = true;
    window.clearTimeout(timer);
    timer = window.setTimeout(() => (copied.value = false), resetMs);
  };

  return { copied, copy };
}
