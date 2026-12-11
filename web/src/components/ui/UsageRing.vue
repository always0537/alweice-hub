<script setup lang="ts">
// A small ring of how much is used, in basis points (1 bp = 0.01 %): full from 100% on, amber
// from 80%, red from 95%; otherwise the parent's color. Faded when the number is old.
import { computed } from 'vue'
import { levelOfBp } from '../../format'

const props = defineProps<{ bp: number; faded?: boolean }>()

const dash = computed(() => `${Math.min(props.bp, 10000) / 100} 100`)
const classes = computed(() => {
  const level = levelOfBp(props.bp)
  return [
    level === 'error' ? 'text-error' : level === 'caution' ? 'text-caution' : '',
    props.faded ? 'opacity-40' : '',
  ]
})
</script>

<template>
  <svg width="14" height="14" viewBox="0 0 16 16" aria-hidden="true" class="shrink-0" :class="classes">
    <circle cx="8" cy="8" r="6" fill="none" stroke="currentColor" stroke-opacity="0.25" stroke-width="2" />
    <!-- From 12 o'clock, clockwise. -->
    <circle
      data-test="usage-ring-arc"
      cx="8"
      cy="8"
      r="6"
      fill="none"
      stroke="currentColor"
      stroke-width="2"
      pathLength="100"
      :stroke-dasharray="dash"
      transform="rotate(-90 8 8)"
    />
  </svg>
</template>
