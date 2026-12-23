<script setup lang="ts">
// The line between two parts of the main area (PRD-42), dragged or moved with the arrow keys to
// give one side what it takes from the other, down to the least each needs.
import { computed, onBeforeUnmount, ref } from 'vue'
import { texts } from '../../texts'
import { type Divider, dividerRange, type Size } from '../../workspace/parts'
import { layout, resizeSplit } from '../../workspace/tabs'

/** `size`: the main area's. */
const { divider, size } = defineProps<{ divider: Divider; size: Size }>()

const isRow = computed(() => divider.dir === 'row')
const range = computed(() => dividerRange(layout.value.root, size, divider))
const dragging = ref(false)

/** Makes the side before the line `to` px long, or as near to that as it can be. */
function moveTo(to: number) {
  if (range.value === null) return
  resizeSplit(divider.path, divider.index, to - range.value.now, size)
}

/** Ends the drag going on; `null` for none. */
let endDrag: (() => void) | null = null
onBeforeUnmount(() => endDrag?.())

function startDrag(e: PointerEvent) {
  if (e.button !== 0 || range.value === null) return
  e.preventDefault()
  const handle = e.currentTarget as HTMLElement
  const at = (ev: PointerEvent) => (isRow.value ? ev.clientX : ev.clientY)
  // From where it was pressed, so that past an end the pointer has to come back to the line.
  const offset = range.value.now - at(e)
  // Over a frame the pointer would be told to the frame only.
  handle.setPointerCapture(e.pointerId)
  dragging.value = true
  const classes = [isRow.value ? 'cursor-col-resize' : 'cursor-row-resize', 'select-none']
  document.body.classList.add(...classes)
  const move = (ev: PointerEvent) => moveTo(offset + at(ev))
  const end = () => {
    endDrag = null
    dragging.value = false
    document.body.classList.remove(...classes)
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
  const [less, more] = isRow.value ? ['ArrowLeft', 'ArrowRight'] : ['ArrowUp', 'ArrowDown']
  if ((e.key !== less && e.key !== more) || range.value === null) return
  e.preventDefault()
  moveTo(range.value.now + (e.key === more ? 16 : -16))
}
</script>

<template>
  <!-- Wider than the line seen, over the edges of both sides. The line is the last pixel of the side
       before: on the first of the other one it would hide the color of the current part's tab. -->
  <div
    role="separator"
    :aria-orientation="isRow ? 'vertical' : 'horizontal'"
    tabindex="0"
    :aria-label="texts.resizeParts"
    :aria-valuenow="Math.round(range?.now ?? 0)"
    :aria-valuemin="Math.round(range?.min ?? 0)"
    :aria-valuemax="Math.round(range?.max ?? 0)"
    class="group/divider absolute z-10 touch-none outline-none"
    :class="isRow ? 'cursor-col-resize' : 'cursor-row-resize'"
    data-test="part-divider"
    @pointerdown="startDrag"
    @keydown="onKey"
  >
    <span
      class="absolute group-hover/divider:bg-accent group-focus-visible/divider:bg-accent"
      :class="[
        isRow ? 'inset-y-0 left-[3px] w-px' : 'inset-x-0 top-[3px] h-px',
        dragging ? 'bg-accent' : 'bg-line',
      ]"
    />
  </div>
</template>
