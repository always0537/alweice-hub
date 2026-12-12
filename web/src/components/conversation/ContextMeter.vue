<script setup lang="ts">
// How much of its context the agent last said it uses (PRD-12 decision 3): a pill with a ring
// and `Ctx <n>%` beside Send, the ring in the accent color until 80%, the tokens on hover or
// focus. Amber from 80%, red from 95%; over the limit it shows the real percent with the ring
// full. Nothing while there is no report. Not searchable: no data-find.
import { computed } from 'vue'
import type { ContextUsage } from '../../api'
import { bpOf, formatTokens, levelOfBp, percentOfBp } from '../../format'
import { texts } from '../../texts'
import UsageRing from '../ui/UsageRing.vue'

const props = defineProps<{ usage: ContextUsage | null }>()

// A size of 0 never comes (the core drops it); guard anyway, so nothing divides by it.
const shown = computed(() => (props.usage && props.usage.size > 0 ? props.usage : null))
const tip = computed(() =>
  shown.value ? texts.contextTokens(formatTokens(shown.value.used), formatTokens(shown.value.size)) : '',
)
const bp = computed(() => (shown.value ? bpOf(shown.value.used, shown.value.size) : 0))
const percent = computed(() => percentOfBp(bp.value))
const color = computed(() => {
  if (!shown.value) return ''
  const level = levelOfBp(bp.value)
  return level === 'error' ? 'text-error' : level === 'caution' ? 'text-caution' : 'text-muted'
})
// The ring takes the accent color while normal; amber and red come from UsageRing itself.
const ring = computed(() => (levelOfBp(bp.value) === 'normal' ? 'text-accent' : ''))
</script>

<template>
  <span
    v-if="shown"
    data-test="context-meter"
    :data-tip="tip"
    tabindex="0"
    role="img"
    :aria-label="tip"
    class="inline-flex items-center gap-[5px] rounded-full border border-line bg-sunken px-2 py-[3px] text-[11.5px] tabular-nums focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent"
    :class="color"
  >
    <span class="inline-flex" :class="ring"><UsageRing :bp="bp" /></span>
    <span data-test="context-percent">{{ texts.contextPercent(percent) }}</span>
  </span>
</template>
