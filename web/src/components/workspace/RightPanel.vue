<script setup lang="ts">
// The files panel (PRD-37): the third column on a wide screen, its width dragged on its left edge
// (or set with the arrow keys, Home and End; a double click resets it), and a drawer over the
// whole screen on a narrow one, with Close at its top. Not drawn at all while closed both ways.
import { ref } from 'vue'
import { texts } from '../../texts'
import { setRightDrawer, ui } from '../../ui'
import { panes } from '../../files/panes'
import { RIGHT_PANEL_WIDTH, rightPanel } from '../../workspace/layout'
import FilePanel from '../files/FilePanel.vue'
import Icon from '../ui/Icon.vue'

const clamp = (w: number) =>
  Math.round(Math.min(RIGHT_PANEL_WIDTH.max, Math.max(RIGHT_PANEL_WIDTH.min, w)))

const resizing = ref(false)

function startResize(e: PointerEvent) {
  if (e.button !== 0) return
  e.preventDefault()
  const handle = e.currentTarget as HTMLElement
  const startX = e.clientX
  const startWidth = rightPanel.width
  handle.setPointerCapture(e.pointerId)
  resizing.value = true
  document.body.classList.add('cursor-col-resize', 'select-none')
  // On the left edge: dragging left widens it.
  const move = (ev: PointerEvent) => (rightPanel.width = clamp(startWidth + startX - ev.clientX))
  const end = () => {
    resizing.value = false
    document.body.classList.remove('cursor-col-resize', 'select-none')
    handle.removeEventListener('pointermove', move)
    handle.removeEventListener('pointerup', end)
    handle.removeEventListener('pointercancel', end)
  }
  handle.addEventListener('pointermove', move)
  handle.addEventListener('pointerup', end)
  handle.addEventListener('pointercancel', end)
}

function onResizeKey(e: KeyboardEvent) {
  const next = {
    ArrowLeft: rightPanel.width + 16,
    ArrowRight: rightPanel.width - 16,
    Home: RIGHT_PANEL_WIDTH.min,
    End: RIGHT_PANEL_WIDTH.max,
  }[e.key]
  if (next === undefined) return
  e.preventDefault()
  rightPanel.width = clamp(next)
}
</script>

<template>
  <aside
    v-if="rightPanel.open || ui.rightDrawer"
    :aria-label="texts.files"
    class="relative flex min-h-0 min-w-0 flex-col border-l border-line bg-bg text-fg max-md:fixed max-md:inset-0 max-md:z-30 motion-safe:max-md:transition-[translate,visibility] motion-safe:max-md:duration-200"
    :class="[
      ui.rightDrawer ? '' : 'max-md:invisible max-md:translate-x-full',
      rightPanel.open ? '' : 'md:hidden',
    ]"
    data-test="right-panel"
  >
    <div class="flex h-11 shrink-0 items-center justify-end border-b border-line px-1.5 md:hidden">
      <button
        type="button"
        class="inline-grid size-7 shrink-0 place-items-center rounded-md text-muted hover:bg-sunken hover:text-fg"
        :aria-label="texts.close"
        :data-tip="texts.close"
        data-test="right-close"
        @click="setRightDrawer(false)"
      >
        <Icon name="close" />
      </button>
    </div>
    <FilePanel :pane="panes.main" />
    <div
      role="separator"
      aria-orientation="vertical"
      tabindex="0"
      :aria-label="texts.resizeSidebar"
      :aria-valuenow="rightPanel.width"
      :aria-valuemin="RIGHT_PANEL_WIDTH.min"
      :aria-valuemax="RIGHT_PANEL_WIDTH.max"
      :data-tip="texts.resizeSidebar"
      class="group/handle absolute inset-y-0 -left-1 z-10 w-2 cursor-col-resize max-md:hidden"
      data-test="right-resize"
      @pointerdown="startResize"
      @dblclick="rightPanel.width = RIGHT_PANEL_WIDTH.initial"
      @keydown="onResizeKey"
    >
      <span
        class="absolute inset-y-0 left-1/2 w-0.5 -translate-x-1/2 bg-accent transition-opacity duration-100 group-hover/handle:opacity-100 group-focus-visible/handle:opacity-100 motion-reduce:transition-none"
        :class="resizing ? 'opacity-100' : 'opacity-0'"
      />
    </div>
  </aside>
</template>
