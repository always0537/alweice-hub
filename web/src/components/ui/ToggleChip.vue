<script setup lang="ts">
// `aria-disabled`, not `disabled`: the browser takes the focus from a disabled button.
import { computed } from 'vue'
import Icon from './Icon.vue'

const {
  on,
  label,
  busy = false,
  offLimits = false,
  why = null,
  marked = null,
  turnsOn = false,
} = defineProps<{
  on: boolean | null
  label: string
  busy?: boolean
  offLimits?: boolean
  why?: string | null
  marked?: string | null
  turnsOn?: boolean
}>()
const emit = defineEmits<{ change: [on: boolean] }>()

const takesPress = computed(() => !offLimits && (on !== null || turnsOn))
const name = computed(() => marked ?? label)

function press() {
  if (takesPress.value) emit('change', !on)
}
</script>

<template>
  <button
    type="button"
    :role="on === null ? undefined : 'switch'"
    class="inline-flex min-h-8 max-w-full items-center gap-1.5 rounded-lg border px-2.5 py-1 text-left text-[13px] text-fg transition-colors duration-100 not-aria-disabled:cursor-pointer not-aria-disabled:hover:bg-surface-hover focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none aria-disabled:cursor-default aria-disabled:opacity-45 motion-reduce:transition-none"
    :class="on ? 'border-accent bg-accent-tint font-semibold' : 'border-line-strong bg-transparent'"
    :aria-checked="on ?? undefined"
    :aria-label="why === null ? name : `${name}: ${why}`"
    :aria-busy="busy || undefined"
    :aria-disabled="!takesPress || undefined"
    @click="press"
  >
    <span class="relative inline-grid size-4 shrink-0 place-items-center" aria-hidden="true">
      <Icon v-if="on" name="check" :size="busy ? 9 : 14" data-test="chip-check" />
      <Icon v-else-if="on === null" name="minus" :size="busy ? 9 : 14" data-test="chip-unknown" />
      <span
        v-else-if="!busy"
        class="size-3 rounded-full border-[1.5px] border-current"
        data-test="chip-empty"
      />
      <span
        v-if="busy"
        class="absolute inset-0 animate-spin rounded-full border-2 border-current border-r-transparent motion-reduce:animate-none"
        data-test="chip-busy"
      />
    </span>
    <span
      class="min-w-0 break-words after:invisible after:block after:h-0 after:overflow-hidden after:font-semibold after:content-[attr(data-label)]"
      :data-label="label"
      >{{ label }}</span
    >
    <span
      v-if="marked !== null"
      class="size-1.5 shrink-0 rounded-full bg-accent"
      aria-hidden="true"
      data-test="chip-mark"
    />
  </button>
</template>
