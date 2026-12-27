<script setup lang="ts">
// A round "i" that tells more about something, in a panel over the page. A mouse opens it by being
// over it, and closes it by leaving both; a press, a tap or a key opens it until the next one, a
// press elsewhere or Escape. One is open at a time. The focus stays on the button, and Tab goes
// from there into the panel.
import { onBeforeUnmount, ref, useId, useTemplateRef, watch } from 'vue'
import { useAnchoredPopover } from './anchoredPopover'
import Icon from './Icon.vue'
import { closed, opened } from './infoTips'

const { label, caution = false } = defineProps<{
  label: string
  /** It warns of something. */
  caution?: boolean
}>()
defineSlots<{ default(props: { close: () => void }): unknown }>()

const GAP = 6
const EDGE = 8
const WIDTH = 360
/** Time for the mouse to cross the gap. */
const LEAVE_MS = 150

const id = useId()
const buttonEl = useTemplateRef<HTMLElement>('button')
const panelEl = useTemplateRef<HTMLElement>('panel')
const { open, place, show, hide, onEscape, onFocusOut } = useAnchoredPopover(
  buttonEl,
  panelEl,
  placeFor,
  () => 'stay',
  undefined,
  true,
)
/** Opened by more than the mouse being over it. */
const isPinned = ref(false)

function placeFor(anchor: DOMRect): Record<string, string> {
  const below = window.innerHeight - anchor.bottom
  const isBelow = below >= anchor.top
  const room = (isBelow ? below : anchor.top) - GAP - EDGE
  const furthest = window.innerWidth - EDGE - WIDTH
  return {
    left: `${Math.max(EDGE, Math.min(anchor.left, furthest))}px`,
    [isBelow ? 'top' : 'bottom']:
      `${(isBelow ? anchor.bottom : window.innerHeight - anchor.top) + GAP}px`,
    maxHeight: `${room}px`,
  }
}

const close = () => hide(false)
watch(
  open,
  (isOpen) => {
    if (isOpen) return opened(close)
    isPinned.value = false
    closed(close)
  },
  { flush: 'sync' },
)

let leaving: ReturnType<typeof setTimeout> | undefined
const stay = () => clearTimeout(leaving)

// A finger sends these too, and then the click.
function onEnter(e: PointerEvent) {
  if (e.pointerType !== 'mouse') return
  stay()
  void show()
}
function onLeave(e: PointerEvent) {
  if (e.pointerType !== 'mouse') return
  stay()
  leaving = setTimeout(() => {
    if (!isPinned.value) close()
  }, LEAVE_MS)
}
function press() {
  if (isPinned.value) return close()
  isPinned.value = true
  void show()
}

// On the document: opened by the mouse, the focus can be anywhere, and Escape would close the
// dialog around it.
const onKey = (e: KeyboardEvent) => void onEscape(e)
document.addEventListener('keydown', onKey, true)
onBeforeUnmount(() => {
  stay()
  document.removeEventListener('keydown', onKey, true)
  close()
})
</script>

<template>
  <button
    ref="button"
    type="button"
    class="group -m-[3px] inline-grid size-8 shrink-0 cursor-pointer place-items-center rounded-full outline-none"
    :class="caution ? 'text-caution' : 'text-muted hover:text-fg'"
    :aria-label="label"
    :aria-expanded="open"
    :aria-controls="id"
    data-test="info-tip"
    @click="press"
    @pointerenter="onEnter"
    @pointerleave="onLeave"
    @focusout="onFocusOut"
  >
    <span
      class="grid size-[26px] place-items-center rounded-full group-hover:bg-sunken group-focus-visible:ring-2 group-focus-visible:ring-accent"
      :class="open && ['bg-sunken', !caution && 'text-fg']"
    >
      <Icon name="info" />
    </span>
  </button>
  <!-- It takes the focus of a press in it, which would go to what is around it and close it. -->
  <div
    :id="id"
    ref="panel"
    popover="manual"
    tabindex="-1"
    role="group"
    :aria-label="label"
    class="scroll-thin fixed inset-auto m-0 w-max max-w-[min(360px,calc(100vw-16px))] overflow-y-auto rounded-lg border border-line-strong bg-surface px-3 py-2.5 text-[13px] text-fg-2 shadow-md outline-none"
    :style="place"
    data-test="info-panel"
    @pointerenter="onEnter"
    @pointerleave="onLeave"
    @focusout="onFocusOut"
  >
    <slot :close="close" />
  </div>
</template>
