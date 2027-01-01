<script setup lang="ts">
import { computed, useId, useTemplateRef } from 'vue'
import type { ContextUsage, Session } from '../../api'
import { bpOf, formatTokens, levelOfBp, percentOfBp } from '../../format'
import { texts } from '../../texts'
import { useAnchoredPopover } from '../ui/anchoredPopover'
import UsageRing from '../ui/UsageRing.vue'
import ContextPanel from './ContextPanel.vue'

const props = defineProps<{ usage: ContextUsage | null; session: Session }>()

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
const ring = computed(() => (levelOfBp(bp.value) === 'normal' ? 'text-accent' : ''))

const WIDTH = 320
const EDGE = 8
const GAP = 4

const panelId = `context-${useId()}`
const buttonEl = useTemplateRef<HTMLButtonElement>('button')
const panelEl = useTemplateRef<HTMLDivElement>('panel')

function placeFor(anchor: DOMRect): Record<string, string> {
  const width = Math.min(WIDTH, window.innerWidth - 2 * EDGE)
  const furthest = window.innerWidth - EDGE - width
  return {
    left: `${Math.max(EDGE, Math.min(anchor.left, furthest))}px`,
    width: `${width}px`,
    bottom: `${window.innerHeight - anchor.top + GAP}px`,
    maxHeight: `${anchor.top - GAP - EDGE}px`,
  }
}

const { open, place, show, hide, onEscape, onFocusOut } = useAnchoredPopover(
  buttonEl,
  panelEl,
  placeFor,
)
const onKey = (e: KeyboardEvent) => void onEscape(e)
</script>

<template>
  <button
    v-if="shown"
    ref="button"
    type="button"
    data-test="context-meter"
    :data-tip="tip"
    :aria-label="tip"
    aria-haspopup="dialog"
    :aria-expanded="open"
    :aria-controls="panelId"
    class="inline-flex items-center gap-[5px] rounded-full border border-line bg-sunken px-2 py-[3px] text-[11.5px] tabular-nums focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent"
    :class="color"
    @click="open ? hide(true) : show()"
    @keydown="onKey"
  >
    <span class="inline-flex" :class="ring"><UsageRing :bp="bp" /></span>
    <span data-test="context-percent">{{ texts.contextPercent(percent) }}</span>
  </button>
  <Teleport v-if="shown" to="body">
    <div
      :id="panelId"
      ref="panel"
      popover="manual"
      role="dialog"
      tabindex="-1"
      :aria-label="texts.context"
      class="scroll-thin fixed inset-auto m-0 overflow-y-auto rounded-lg border border-line bg-surface p-3 text-[13px] text-fg shadow-md outline-none"
      :style="place"
      data-test="context-panel"
      @keydown="onKey"
      @focusout="onFocusOut"
    >
      <ContextPanel v-if="open" :usage="shown" :session="session" />
    </div>
  </Teleport>
</template>
