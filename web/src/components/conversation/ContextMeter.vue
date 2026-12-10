<script setup lang="ts">
// How much of its context the agent last said it uses (PRD-12 decision 3): a small ring and
// the percent beside Send, the tokens on hover or focus. Amber from 80%, red from 95%; over the
// limit it shows the real percent with the ring full. Nothing while there is no report. Not
// searchable: no data-find.
import { computed } from 'vue'
import type { ContextUsage } from '../../api'
import { formatTokens, usageLevel, usagePercent } from '../../format'
import { texts } from '../../texts'

const props = defineProps<{ usage: ContextUsage | null }>()

// A size of 0 never comes (the core drops it); guard anyway, so nothing divides by it.
const shown = computed(() => (props.usage && props.usage.size > 0 ? props.usage : null))
const tip = computed(() =>
  shown.value ? texts.contextTokens(formatTokens(shown.value.used), formatTokens(shown.value.size)) : '',
)
const percent = computed(() => (shown.value ? usagePercent(shown.value.used, shown.value.size) : 0))
const color = computed(() => {
  if (!shown.value) return ''
  const level = usageLevel(shown.value.used, shown.value.size)
  return level === 'error' ? 'text-error' : level === 'caution' ? 'text-caution' : 'text-muted'
})
const dash = computed(() =>
  shown.value ? `${Math.min(shown.value.used / shown.value.size, 1) * 100} 100` : '0 100',
)
</script>

<template>
  <span
    v-if="shown"
    data-test="context-meter"
    :data-tip="tip"
    tabindex="0"
    role="img"
    :aria-label="tip"
    class="inline-flex items-center gap-1 rounded text-[12.5px] tabular-nums focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent"
    :class="color"
  >
    <svg width="14" height="14" viewBox="0 0 16 16" aria-hidden="true" class="shrink-0">
      <circle cx="8" cy="8" r="6" fill="none" stroke="currentColor" stroke-opacity="0.25" stroke-width="2" />
      <!-- From 12 o'clock, clockwise. -->
      <circle
        data-test="context-ring"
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
    <span data-test="context-percent">{{ texts.contextPercent(percent) }}</span>
  </span>
</template>
