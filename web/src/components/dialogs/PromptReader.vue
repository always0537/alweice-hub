<script setup lang="ts">
// A system prompt as it reads (PRD-65): what is typed so far, saved or not. HTML in it is shown as
// text (Markdown.vue): whoever wrote the file is not trusted.
import { computed, nextTick, onBeforeUnmount, onMounted, useTemplateRef, watch } from 'vue'
import type { BlockBox } from '../../files/markdownFile'
import { placeAt, scrollTopOf, type Spot } from '../../promptPlace'
import Markdown from '../ui/Markdown.vue'

const props = defineProps<{
  text: string
  label: string
  /** Said when there is no text. */
  empty: string
  /** Where it was left, kept up to date. */
  spot: Spot
}>()

const el = useTemplateRef<HTMLElement>('scroll')
const lines = computed(() => props.text.split('\n'))
/** The lines of what is on screen, which is not `lines` right after the text changed. */
let drawn = lines.value

function boxes(): BlockBox[] {
  const scroller = el.value!
  const base = scroller.getBoundingClientRect().top - scroller.scrollTop
  return [...scroller.querySelectorAll<HTMLElement>('[data-source-line]')].map((block) => {
    const { top, bottom } = block.getBoundingClientRect()
    return { line: Number(block.dataset.sourceLine), top: top - base, bottom: bottom - base }
  })
}

/** Where `restore` scrolled to; `null` once the user went on from there. */
let restored: number | null = null

function note() {
  const scroller = el.value
  if (!scroller) return
  // The place itself may not fit this layout exactly: kept as it is, going back and forth between
  // two of them moves nothing.
  if (restored !== null && Math.abs(scroller.scrollTop - restored) <= 1) return
  restored = null
  props.spot.place = placeAt(boxes(), scroller.scrollTop, drawn)
}

function restore() {
  const scroller = el.value
  if (!scroller) return
  const top = scrollTopOf(boxes(), props.spot.place, drawn)
  scroller.scrollTop = top === 'end' ? scroller.scrollHeight : top
  restored = scroller.scrollTop
}

/** With the scrollbar: one that comes or goes with the text is no other width. */
let width = 0
const resizer = new ResizeObserver(() => {
  const before = width
  width = el.value?.offsetWidth ?? 0
  if (before !== 0 && width !== before) restore()
})

let frame: number | null = null
function onScroll() {
  frame ??= requestAnimationFrame(() => {
    frame = null
    // With another width the browser may have scrolled by itself: what counts is where it was.
    if (el.value?.offsetWidth === width) note()
  })
}

watch(
  () => props.text,
  async () => {
    note()
    await nextTick()
    drawn = lines.value
    restore()
  },
)
onMounted(() => {
  width = el.value!.offsetWidth
  resizer.observe(el.value!)
  restore()
})
onBeforeUnmount(() => {
  resizer.disconnect()
  if (frame !== null) cancelAnimationFrame(frame)
  note()
})
</script>

<template>
  <div
    ref="scroll"
    class="relative min-h-0 flex-1 overflow-y-auto overscroll-contain rounded-lg border border-line bg-sunken px-3.5 py-3 text-[15px] leading-[1.7] [scrollbar-width:thin] [overflow-wrap:anywhere] focus-visible:-outline-offset-1"
    role="region"
    tabindex="0"
    :aria-label="label"
    data-test="prompt-reader"
    @scroll.passive="onScroll"
  >
    <div class="mx-auto max-w-[720px]">
      <p v-if="text === ''" class="text-muted">{{ empty }}</p>
      <Markdown v-else :text="text" source-lines />
    </div>
  </div>
</template>
