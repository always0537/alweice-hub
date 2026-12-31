<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, useTemplateRef } from 'vue'
import { paneWidth, setPaneWidth, severalPanes } from '../../files/extraPanes'
import { MAIN, type PaneId } from '../../files/panes'
import { texts } from '../../texts'
import { clampWidth, RIGHT_PANEL_WIDTH } from '../../workspace/layout'

const {
  pane,
  most = RIGHT_PANEL_WIDTH.max,
  alone = false,
} = defineProps<{ pane: PaneId; most?: number; alone?: boolean }>()

const handleEl = useTemplateRef<HTMLElement>('handle')
const max = computed(() => Math.min(RIGHT_PANEL_WIDTH.max, most))
const width = computed(() => Math.min(paneWidth(pane), max.value))
const resizing = ref(false)
const isAmongPanes = computed(() => severalPanes.value && !alone)

async function resize(to: number) {
  const next = Math.min(clampWidth(to), max.value)
  if (next === width.value) return
  if (alone) {
    setPaneWidth(pane, next)
    return
  }
  const column = handleEl.value?.parentElement
  const columns = column?.parentElement
  if (!column || !columns) return
  const before = column.getBoundingClientRect().right
  setPaneWidth(pane, next)
  await nextTick()
  columns.scrollLeft += column.getBoundingClientRect().right - before
}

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
    :class="isAmongPanes ? 'left-0 w-1.5' : '-left-1 w-2'"
    :data-test="pane === MAIN ? 'right-resize' : 'pane-resize'"
    @pointerdown="startResize"
    @dblclick="resize(RIGHT_PANEL_WIDTH.initial)"
    @keydown="onKey"
  >
    <span
      class="absolute inset-y-0 w-0.5 bg-accent transition-opacity duration-100 group-hover/handle:opacity-100 group-focus-visible/handle:opacity-100 motion-reduce:transition-none"
      :class="[
        isAmongPanes ? 'left-0' : 'left-1/2 -translate-x-1/2',
        resizing ? 'opacity-100' : 'opacity-0',
      ]"
    />
  </div>
</template>
