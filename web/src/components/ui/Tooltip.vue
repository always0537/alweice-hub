<script setup lang="ts">
// The one tooltip for the app: shows the data-tip of whatever is hovered or keyboard-focused.
// Whether it is showing is kept here, not read from :popover-open.
import { nextTick, onBeforeUnmount, onMounted, ref, useTemplateRef } from 'vue'

const tipEl = useTemplateRef<HTMLDivElement>('tip')
const text = ref('')

const DELAY = 450
/** Right after a tooltip closes, the next one shows without the delay. */
const WARM = 300

let target: HTMLElement | null = null
let shown = false
let timer: ReturnType<typeof setTimeout> | undefined
let lastHide = 0

function position(el: HTMLElement) {
  const r = el.getBoundingClientRect()
  const tip = tipEl.value!
  // Measured at the top left: at its old position the width is limited by the distance to the
  // right edge.
  tip.style.left = '0px'
  tip.style.top = '0px'
  const w = tip.offsetWidth
  const h = tip.offsetHeight
  const below = r.top - h - 8 < 4
  const left = Math.min(Math.max(8, r.left + r.width / 2 - w / 2), window.innerWidth - w - 8)
  tip.style.left = `${left}px`
  tip.style.top = `${below ? r.bottom + 6 : r.top - h - 6}px`
}

async function show(el: HTMLElement) {
  const t = el.dataset.tip?.trim()
  if (!t) return
  target = el
  text.value = t
  await nextTick()
  const tip = tipEl.value
  if (target !== el || !tip) return
  if (!shown) {
    tip.showPopover()
    shown = true
  }
  position(el)
}

function hide() {
  clearTimeout(timer)
  timer = undefined
  if (target) lastHide = Date.now()
  target = null
  text.value = ''
  if (shown) {
    shown = false
    tipEl.value?.hidePopover()
  }
}

function schedule(el: HTMLElement) {
  if (el === target) return
  clearTimeout(timer)
  if (Date.now() - lastHide < WARM || target) show(el)
  else timer = setTimeout(() => show(el), DELAY)
}

const tipOf = (e: Event) =>
  (e.target as Element | null)?.closest?.<HTMLElement>('[data-tip]') ?? null

function onOver(e: PointerEvent) {
  if (e.pointerType !== 'mouse') return
  const el = tipOf(e)
  if (el) schedule(el)
  else if (target || timer) hide()
}

// Keyboard focus only, not focus from a mouse click.
function onFocus(e: FocusEvent) {
  const el = tipOf(e)
  if (el?.matches(':focus-visible')) schedule(el)
}

const onKey = (e: KeyboardEvent) => e.key === 'Escape' && hide()

const events: [string, EventListener, boolean][] = [
  ['pointerover', onOver as EventListener, false],
  ['focusin', onFocus as EventListener, false],
  ['focusout', hide, false],
  ['pointerdown', hide, true],
  ['scroll', hide, true],
  ['keydown', onKey as EventListener, false],
]
onMounted(() => {
  for (const [name, fn, capture] of events) document.addEventListener(name, fn, capture)
  document.documentElement.addEventListener('pointerleave', hide)
})
onBeforeUnmount(() => {
  for (const [name, fn, capture] of events) document.removeEventListener(name, fn, capture)
  document.documentElement.removeEventListener('pointerleave', hide)
  clearTimeout(timer)
})
</script>

<template>
  <div
    ref="tip"
    popover="manual"
    role="tooltip"
    class="pointer-events-none fixed inset-auto m-0 max-w-[min(360px,calc(100vw-16px))] rounded-md border border-line-strong bg-surface px-2 py-1 text-xs leading-snug break-words text-fg-2 shadow-md"
  >
    {{ text }}
  </div>
</template>
