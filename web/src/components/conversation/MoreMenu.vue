<script setup lang="ts">
// The "⋯" button and what it opens: the conversation's agent, its session id with Copy (for the
// agent's own CLI), its working folder, and End while it runs. The same button sits on the
// composer's toolbar and on the ended bar (there without End). The panel is a popover so the
// ended bar, which clips its progress line, can't clip it; whether it is open is kept here.
// Escape and a click elsewhere close it; Escape gives the focus back to the button.
import { nextTick, onBeforeUnmount, ref, useId, useTemplateRef } from 'vue'
import type { Session } from '../../api'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import CopyBtn from '../ui/CopyBtn.vue'
import Icon from '../ui/Icon.vue'

const props = defineProps<{
  session: Session
  /** Offers End (a conversation that runs). */
  canEnd: boolean
  ending?: boolean
  endError?: string
}>()
const emit = defineEmits<{ end: [] }>()

const panelId = `more-${useId()}`
const buttonEl = useTemplateRef<HTMLButtonElement>('button')
const panelEl = useTemplateRef<HTMLDivElement>('panel')
const open = ref(false)
const place = ref<Record<string, string>>({})

function position() {
  const r = buttonEl.value!.getBoundingClientRect()
  const width = Math.min(360, window.innerWidth - 16)
  const left = Math.max(8, Math.min(r.left, window.innerWidth - 8 - width))
  const above = r.top - 8
  const below = window.innerHeight - r.bottom - 8
  place.value = {
    left: `${left}px`,
    width: `${width}px`,
    ...(above >= below
      ? { bottom: `${window.innerHeight - r.top + 4}px`, maxHeight: `${above}px` }
      : { top: `${r.bottom + 4}px`, maxHeight: `${below}px` }),
  }
}

async function show() {
  if (open.value) return
  position()
  open.value = true
  panelEl.value?.showPopover()
  await nextTick()
  panelEl.value?.focus()
}

function hide(refocus: boolean) {
  if (!open.value) return
  open.value = false
  panelEl.value?.hidePopover()
  if (refocus) buttonEl.value?.focus()
}

function onKey(e: KeyboardEvent) {
  if (e.key !== 'Escape' || !open.value) return
  e.preventDefault()
  e.stopPropagation()
  hide(true)
}

/** A click or a focus outside the button and the panel closes it. */
function inside(target: EventTarget | null) {
  return (
    target instanceof Node &&
    (buttonEl.value?.contains(target) === true || panelEl.value?.contains(target) === true)
  )
}
function onPointerDown(e: PointerEvent) {
  if (open.value && !inside(e.target)) hide(false)
}
function onFocusOut(e: FocusEvent) {
  if (open.value && e.relatedTarget !== null && !inside(e.relatedTarget)) hide(false)
}
// Placed where the button was: once the page, or a box the button is in, scrolls or resizes it
// would float away. Other scrolling is fine: the panel itself, or the conversation above the
// button, which scrolls as an answer arrives. A resize's target is the window, not a node.
function onScroll(e: Event) {
  if (!open.value) return
  if (e.target instanceof Node && buttonEl.value && !e.target.contains(buttonEl.value)) return
  hide(false)
}
document.addEventListener('pointerdown', onPointerDown, true)
window.addEventListener('scroll', onScroll, true)
window.addEventListener('resize', onScroll)
onBeforeUnmount(() => {
  document.removeEventListener('pointerdown', onPointerDown, true)
  window.removeEventListener('scroll', onScroll, true)
  window.removeEventListener('resize', onScroll)
})
</script>

<template>
  <button
    ref="button"
    type="button"
    class="inline-grid size-7 shrink-0 place-items-center rounded-md text-muted transition-colors duration-100 hover:bg-surface-hover hover:text-fg"
    :class="open ? 'bg-surface-hover text-fg' : ''"
    :aria-label="texts.conversationDetails"
    :data-tip="texts.conversationDetails"
    aria-haspopup="dialog"
    :aria-expanded="open"
    :aria-controls="panelId"
    data-test="more"
    @click="open ? hide(true) : show()"
    @keydown="onKey"
  >
    <Icon name="more" />
  </button>
  <div
    :id="panelId"
    ref="panel"
    popover="manual"
    role="dialog"
    tabindex="-1"
    :aria-label="texts.conversationDetails"
    class="scroll-thin fixed inset-auto m-0 hidden flex-col gap-2.5 open:flex overflow-y-auto rounded-lg border border-line bg-surface p-3 text-[13px] text-fg shadow-md outline-none"
    :style="place"
    data-test="more-menu"
    @keydown="onKey"
    @focusout="onFocusOut"
  >
    <p class="font-medium break-words" data-test="session-agent">{{ props.session.agentName }}</p>
    <div class="flex min-w-0 flex-col gap-0.5">
      <span class="flex items-center justify-between gap-2 text-[12px] text-muted">
        {{ texts.sessionId }}
        <CopyBtn :text="props.session.agentSessionId" :label="texts.copy" data-test="copy-id" />
      </span>
      <code class="font-mono text-[12px] break-all text-fg-2" data-test="session-id">{{
        props.session.agentSessionId
      }}</code>
    </div>
    <p class="font-mono text-[12px] break-all text-fg-2" data-test="session-cwd">
      {{ props.session.cwd }}
    </p>
    <div v-if="props.canEnd" class="flex flex-col items-start gap-1.5 border-t border-line pt-2.5">
      <Btn size="sm" :disabled="props.ending" data-test="end-session" @click="emit('end')">
        {{ texts.end }}
      </Btn>
      <p v-if="props.endError" class="text-error" role="alert" data-test="end-error">
        {{ props.endError }}
      </p>
    </div>
  </div>
</template>
