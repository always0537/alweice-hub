<script setup lang="ts">
// The main area (PRD-42): its parts side by side and above each other, each with its own tab bar and
// content. On a narrow screen only the current part, without its tab bar (NarrowBar has the tabs).
//
// Every part lies flat in here, placed by where the tree puts it (`rectsOf`), in the order the parts
// were made (ADR-42-1): splitting and closing moves no element of the other parts in the page, and
// so loads no frame of theirs again.
//
// The part used last is the current one: pressed or focused anywhere in it.
//
// A tab dragged over the content of a part goes in a new part on the side it is near, or in this
// part from the middle; where the tab will be is in color meanwhile.
import { computed, nextTick, onBeforeUnmount, onMounted, ref, useTemplateRef, watch } from 'vue'
import { focusCurrentTab, narrowScreen } from '../../workspace/layout'
import { touchPrimary } from '../../touch'
import {
  canSplit,
  type PartId,
  type Rect,
  rectsOf,
  sideAt,
  type Size,
} from '../../workspace/parts'
import {
  draggedTab,
  dragTabOut,
  dragTabOver,
  dropTab,
  dropTarget,
  partsCovered,
  refuseDrag,
} from '../../workspace/tabDrag'
import {
  activeTab,
  currentPart,
  layout,
  parts,
  partsInView,
  type PartView,
  rectAfterMove,
  tabKey,
  type Target,
  usePart,
} from '../../workspace/tabs'
import PartContent from './PartContent.vue'
import PartDivider from './PartDivider.vue'
import TabBar from './TabBar.vue'

/** `detached`: in a window with nothing beside its tabs. */
defineProps<{ collapsed: boolean; detached: boolean }>()
const emit = defineEmits<{ showSidebar: [] }>()

const root = useTemplateRef<HTMLElement>('root')
/** `null` until the page has it. */
const size = ref<Size | null>(null)
function measure() {
  const { width, height } = root.value!.getBoundingClientRect()
  size.value = { width, height }
}
const resizer = new ResizeObserver(measure)
onMounted(() => {
  measure()
  resizer.observe(root.value!)
})
onBeforeUnmount(() => resizer.disconnect())

const several = computed(() => parts.value.length > 1)
const placed = computed(() => rectsOf(layout.value.root, size.value ?? { width: 0, height: 0 }))
// One part alone fills the main area whatever its size. Several wait for the size: a conversation
// or an editor drawn 0 px wide first would lose its place.
const shown = computed(() => (several.value && size.value === null ? [] : partsInView.value))

const px = ({ x, y, width, height }: Rect) => ({
  left: `${x}px`,
  top: `${y}px`,
  width: `${width}px`,
  height: `${height}px`,
})
const styleOf = (id: PartId) =>
  several.value && !narrowScreen.value ? px(placed.value.parts.get(id)!) : { inset: '0' }

/** The parts in the top left and the top right corner, which have the buttons of the two sides. */
const corners = computed(() => {
  const right = size.value?.width ?? 0
  // From left to right; sizes that are fractions do not add up to the last digit.
  const top = [...placed.value.parts].filter(([, r]) => r.y === 0)
  return {
    left: top.find(([, r]) => r.x === 0)?.[0],
    right: top.filter(([, r]) => Math.abs(r.x + r.width - right) < 1).at(-1)?.[0],
  }
})

const isCurrent = (p: PartView) => p.id === currentPart.value
const activeOf = (p: PartView) => (isCurrent(p) ? activeTab.value : p.active)

/** How long after a press ends its click may take to come: with touch it is not there at once. */
const CLICK_MS = 300
/** Settles once the press going on is over and its click, if it is one, was seen to. */
function released(): Promise<void> {
  return new Promise((resolve) => {
    const listening = new AbortController()
    const options = { capture: true, signal: listening.signal }
    const endIn = (ms: number) => () => setTimeout(() => {
      listening.abort()
      resolve()
    }, ms)
    window.addEventListener('pointerup', endIn(CLICK_MS), options)
    window.addEventListener('click', endIn(0), options)
    window.addEventListener('pointercancel', endIn(0), options)
  })
}
/**
 * A press on a tab that is not the current one of its part is most likely a click that goes to it.
 * The address then goes there at once: by way of the tab current there before, going back would lead
 * to a tab the user never went to.
 */
function onPress(p: PartView, e: PointerEvent) {
  const key = (e.target as Element).closest<HTMLElement>('[data-key]')?.dataset.key
  const toOther = key !== undefined && (p.active === null || key !== tabKey(p.active))
  usePart(p.id, toOther ? released() : undefined)
}

// A press in a frame (an html preview) is told to its own page only. Out here the window loses the
// focus to it; from one frame to another it does not even that, so it is looked at from time to time.
const FRAME_MS = 250
let watching: ReturnType<typeof setInterval> | undefined
let frame: Element | null = null
function followFrame() {
  const at = document.activeElement
  if (at === frame) return
  frame = at
  const id = at instanceof HTMLIFrameElement && at.closest<HTMLElement>('[data-part-box]')?.dataset.partBox
  if (id) usePart(id)
}
function onWindowBlur() {
  frame = null
  followFrame()
  clearInterval(watching)
  watching = setInterval(followFrame, FRAME_MS)
}
const onWindowFocus = () => clearInterval(watching)
window.addEventListener('blur', onWindowBlur)
window.addEventListener('focus', onWindowFocus)
onBeforeUnmount(() => {
  clearInterval(watching)
  window.removeEventListener('blur', onWindowBlur)
  window.removeEventListener('focus', onWindowFocus)
})

/** Where a tab dropped on the content of part `id` goes. */
function targetOf(e: DragEvent, id: PartId): Target {
  const area = (e.currentTarget as HTMLElement).getBoundingClientRect()
  const side = narrowScreen.value ? null : sideAt(area, e.clientX, e.clientY)
  return side && canSplit(placed.value.parts.get(id)!, side) ? { part: id, side } : { part: id }
}
function onDragOver(e: DragEvent, id: PartId) {
  if (touchPrimary()) refuseDrag(e)
  else dragTabOver(e, targetOf(e, id))
}
function onDrop(e: DragEvent, id: PartId) {
  if (touchPrimary()) refuseDrag(e)
  else dropTab(e, targetOf(e, id))
}
/** Where the tab dragged would be; on a tab bar the bar tells. */
const dropRect = computed(() => {
  const to = dropTarget.value
  if (to === null || size.value === null || ('index' in to && to.index !== undefined)) return null
  if (narrowScreen.value) return { x: 0, y: 0, ...size.value }
  return rectAfterMove(draggedTab.value, to, size.value)
})

// The focus in a part that goes, for whatever reason, does not go with it. Seen before the page is
// updated: after it nothing tells where the focus was.
watch(
  () => shown.value.map((p) => p.id),
  (now, before) => {
    const box = document.activeElement?.closest<HTMLElement>('[data-part-box]')
    const id = box?.dataset.partBox
    if (id === undefined || !before.includes(id) || now.includes(id)) return
    void nextTick(() => {
      if (document.activeElement === document.body) focusCurrentTab()
    })
  },
)
</script>

<template>
  <div ref="root" class="relative min-h-0 min-w-0 flex-1 overflow-hidden" data-test="parts">
    <div
      v-for="p in shown"
      :key="p.id"
      class="absolute flex flex-col"
      :style="styleOf(p.id)"
      :data-part-box="p.id"
      @pointerdown="onPress(p, $event)"
      @focusin="usePart(p.id)"
    >
      <TabBar
        v-if="!narrowScreen"
        :part="p"
        :active="activeOf(p)"
        :marked="several && isCurrent(p)"
        :show-sidebar="collapsed && !detached && p.id === corners.left"
        :files="!detached && p.id === corners.right"
        @show-sidebar="emit('showSidebar')"
      />
      <div
        class="relative flex min-h-0 min-w-0 flex-1 flex-col"
        data-test="part-area"
        @dragover="onDragOver($event, p.id)"
        @dragleave="dragTabOut($event, p.id)"
        @drop="onDrop($event, p.id)"
      >
        <PartContent :part="p" :current="isCurrent(p)" />
        <div v-if="partsCovered" class="absolute inset-0 z-20" data-test="part-cover" />
      </div>
    </div>
    <template v-if="several && size && !narrowScreen">
      <PartDivider
        v-for="d in placed.dividers"
        :key="[d.dir, ...d.path, d.index].join(' ')"
        :divider="d"
        :size="size"
        :style="px(d.rect)"
      />
    </template>
    <div
      v-if="dropRect"
      class="pointer-events-none absolute z-30 border-2 border-accent bg-accent-tint"
      :style="px(dropRect)"
      data-test="drop-mark"
    />
  </div>
</template>
