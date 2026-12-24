<script setup lang="ts">
// An on/off switch. It never changes by itself: a press asks for the other value with `change`,
// and `on` is what is true. While `busy` it keeps the focus (`aria-disabled`, not `disabled`: the
// browser takes the focus from a disabled button) and takes no press.
const {
  on,
  label,
  disabled = false,
  busy = false,
} = defineProps<{ on: boolean; label: string; disabled?: boolean; busy?: boolean }>()
const emit = defineEmits<{ change: [on: boolean] }>()

function press() {
  if (!disabled && !busy) emit('change', !on)
}
</script>

<template>
  <button
    type="button"
    role="switch"
    class="inline-flex h-5 w-9 shrink-0 items-center rounded-full border p-0.5 transition-colors duration-100 not-aria-disabled:cursor-pointer disabled:opacity-45 motion-reduce:transition-none"
    :class="on ? 'border-accent bg-accent' : 'border-muted bg-sunken'"
    :aria-checked="on"
    :aria-label="label"
    :aria-busy="busy || undefined"
    :aria-disabled="busy || undefined"
    :disabled="disabled"
    @click="press"
  >
    <span
      class="size-3.5 rounded-full transition-transform duration-100 motion-reduce:transition-none"
      :class="[
        on ? 'translate-x-4 bg-accent-ink' : 'bg-muted',
        busy && 'animate-pulse ring-2 ring-current/40',
      ]"
      aria-hidden="true"
    />
  </button>
</template>
