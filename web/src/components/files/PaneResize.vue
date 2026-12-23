<script setup lang="ts">
// The left edge of a file list, dragged to change its width (or set with the arrow keys, Home and
// End; a double click resets it). The list's right edge stays where it is on screen, so the edge
// dragged follows the pointer: where the lists scroll sideways, they are scrolled along.
import { computed, nextTick, onBeforeUnmount, ref, useTemplateRef } from 'vue'
import { paneWidth, setPaneWidth, severalPanes } from '../../files/extraPanes'
import { MAIN, type PaneId } from '../../files/panes'
import { texts } from '../../texts'
import { clampWidth, RIGHT_PANEL_WIDTH } from '../../workspace/layout'

/** `most`: the width it stops at, where that is less than a list can have. */
const { pane, most = RIGHT_PANEL_WIDTH.max } = defineProps<{ pane: PaneId; most?: number }>()

const handleEl = useTemplateRef<HTMLElement>('handle')
const max = computed(() => Math.min(RIGHT_PANEL_WIDTH.max, most))
const width = computed(() => Math.min(paneWidth(pane), max.value))
const resizing = ref(false)

async function resize(to: number) {
  const column = handleEl.value?.parentElement
  const columns = column?.parentElement
  if (!column || !columns) return
  const next = Math.min(clampWidth(to), max.value)
  // Where the edge does not move, a list wider than `most` keeps its width.
  if (next === width.value) return
  const before = column.getBoundingClientRect().right
  setPaneWidth(pane, next)
  await nextTick()
  columns.scrollLeft += column.getBoundingClientRect().right - before
}

/** Ends the drag going on; `null` for none. */
let endDrag: (() => void) | null = null
onBeforeUnmount(() => endDrag?.())

function startResize(e: PointerEvent) {
  if (e.button !== 0) return
  e.preventDefault()
  const handle = e.currentTarget as HTMLElement
  const startX = e.clientX
  const startWidth = width.value
  handle.setPointerCapture(e.pointerId)
  resizing.value = true
  document.body.classList.add('cursor-col-resize', 'select-none')
  // On the left edge: dragging left widens it.
  const move = (ev: PointerEvent) => void resize(startWidth + startX - ev.clientX)
  const end = () => {
    endDrag = null
    resizing.value = false
    document.body.classList.remove('cursor-col-resize', 'select-none')
    handle.removeEventListener('pointermove', move)
    handle.removeEventListener('pointerup', end)
    handle.removeEventListener('pointercancel', end)
  }
  endDrag = end
  handle.addEventListener('pointermove', move)
  handle.addEventListener('pointerup', end)
  handle.addEventListener('pointercancel', end)
}

function onKey(e: KeyboardEvent) {
  const next = {
    ArrowLeft: width.value + 16,
    ArrowRight: width.value - 16,
    Home: RIGHT_PANEL_WIDTH.min,
    End: max.value,
  }[e.key]
  if (next === undefined) return
  e.preventDefault()
  void resize(next)
}
</script>

<template>
  <!-- Half outside the panel while the main list is alone; among several inside its own list, as
  what is outside would be cut off where they scroll. -->
  <div
    ref="handle"
    role="separator"
    aria-orientation="vertical"
    tabindex="0"
    :aria-label="texts.resizeSidebar"
    :aria-valuenow="width"
    :aria-valuemin="RIGHT_PANEL_WIDTH.min"
    :aria-valuemax="max"
    :data-tip="texts.resizeSidebar"
    class="group/handle absolute inset-y-0 z-10 cursor-col-resize max-md:hidden"
    :class="severalPanes ? 'left-0 w-1.5' : '-left-1 w-2'"
    :data-test="pane === MAIN ? 'right-resize' : 'pane-resize'"
    @pointerdown="startResize"
    @dblclick="resize(RIGHT_PANEL_WIDTH.initial)"
    @keydown="onKey"
  >
    <span
      class="absolute inset-y-0 w-0.5 bg-accent transition-opacity duration-100 group-hover/handle:opacity-100 group-focus-visible/handle:opacity-100 motion-reduce:transition-none"
      :class="[
        severalPanes ? 'left-0' : 'left-1/2 -translate-x-1/2',
        resizing ? 'opacity-100' : 'opacity-0',
      ]"
    />
  </div>
</template>
