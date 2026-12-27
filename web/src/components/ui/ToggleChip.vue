<script setup lang="ts">
// An on/off switch as a small button with its name on it, for several in one line. It never
// changes by itself: a press asks for the other value. `off-limits` and `busy` both keep the focus
// (`aria-disabled`, not `disabled`: the browser takes the focus from a disabled button). While
// nobody knows whether it is on it is no switch: that would have to say one of the two.
import Icon from './Icon.vue'

const {
  on,
  busy = false,
  offLimits = false,
  why = null,
} = defineProps<{
  /** `null`: not known. */
  on: boolean | null
  label: string
  /** Something goes on with it. */
  busy?: boolean
  /** It takes no press. */
  offLimits?: boolean
  /** Why it takes no press, for those who cannot see it. */
  why?: string | null
}>()
const emit = defineEmits<{ change: [on: boolean] }>()

function press() {
  if (!offLimits && on !== null) emit('change', !on)
}
</script>

<template>
  <button
    type="button"
    :role="on === null ? undefined : 'switch'"
    class="inline-flex min-h-8 max-w-full items-center gap-1.5 rounded-lg border px-2.5 py-1 text-left text-[13px] text-fg transition-colors duration-100 not-aria-disabled:cursor-pointer not-aria-disabled:hover:bg-surface-hover focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none aria-disabled:cursor-default aria-disabled:opacity-45 motion-reduce:transition-none"
    :class="on ? 'border-accent bg-accent-tint font-semibold' : 'border-line-strong bg-transparent'"
    :aria-checked="on ?? undefined"
    :aria-label="why === null ? label : `${label}: ${why}`"
    :aria-busy="busy || undefined"
    :aria-disabled="offLimits || on === null || undefined"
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
      <!-- Where nothing may move, a ring with a gap that stands still. -->
      <span
        v-if="busy"
        class="absolute inset-0 animate-spin rounded-full border-2 border-current border-r-transparent motion-reduce:animate-none"
        data-test="chip-busy"
      />
    </span>
    <!-- As wide as in bold, so that a press does not move the ones after it. -->
    <span
      class="min-w-0 break-words after:invisible after:block after:h-0 after:overflow-hidden after:font-semibold after:content-[attr(data-label)]"
      :data-label="label"
      >{{ label }}</span
    >
  </button>
</template>
