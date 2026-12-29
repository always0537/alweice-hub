<script setup lang="ts">
// The file lists as tabs on a narrow screen (PRD-43), where one shows at a time: the tabs scroll
// sideways, with the mouse wheel too; Transfers and New panel stay beside them. There with the main
// list alone too, as those two have no other place there. Closing a list is on its own top, not
// here, where it would be pressed by mistake.
import { computed, onBeforeUnmount, onMounted, useTemplateRef, watch } from 'vue'
import { activePane, scrollToShow, showTab } from '../../files/extraPanes'
import { paneNames } from '../../files/paneNames'
import { allPanes, type PaneId } from '../../files/panes'
import { scrollSideways } from '../../tabWheel'
import { texts } from '../../texts'
import NewPanelButton from './NewPanelButton.vue'
import TransfersButton from './TransfersButton.vue'

const tabs = computed(() => {
  const list = allPanes()
  const names = paneNames(list)
  return list.map(({ id }, i) => ({ id, name: names[i]! }))
})

const stripEl = useTemplateRef<HTMLElement>('strip')
const tabOf = (id: PaneId) =>
  stripEl.value?.querySelector<HTMLElement>(`[data-pane="${id}"]`) ?? null

// Not `scrollIntoView`: that would scroll the page along to a drawer still off screen.
function keepInView() {
  const tab = tabOf(activePane.value)
  if (tab && stripEl.value) scrollToShow(tab, stripEl.value)
}
// Its width too: Transfers beside it grows and shrinks with its count.
const resizes = new ResizeObserver(keepInView)
onMounted(() => {
  keepInView()
  if (stripEl.value) resizes.observe(stripEl.value)
})
onBeforeUnmount(() => resizes.disconnect())
// The names too: a list moved to another folder has a wider or narrower tab.
watch(() => [activePane.value, ...tabs.value.map((t) => t.name)].join('\u0000'), keepInView, {
  flush: 'post',
})

function onKey(e: KeyboardEvent) {
  // Alt and an arrow is the browser's own Back.
  if (e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return
  const n = tabs.value.length
  const at = tabs.value.findIndex((t) => t.id === activePane.value)
  const to = { ArrowLeft: (at - 1 + n) % n, ArrowRight: (at + 1) % n, Home: 0, End: n - 1 }[e.key]
  if (to === undefined) return
  e.preventDefault()
  const { id } = tabs.value[to]!
  showTab(id)
  tabOf(id)?.focus({ preventScroll: true })
}
</script>

<template>
  <div
    class="flex h-10 shrink-0 items-center gap-1.5 border-b border-line pr-2"
    data-test="pane-tabs"
  >
    <div
      ref="strip"
      role="tablist"
      :aria-label="texts.files"
      class="scroll-thin flex h-full min-w-0 flex-1 items-stretch overflow-x-auto overflow-y-hidden"
      @keydown="onKey"
      @wheel="scrollSideways"
    >
      <button
        v-for="t in tabs"
        :key="t.id"
        type="button"
        role="tab"
        class="shrink-0 border-r border-line px-3 text-[12.5px] whitespace-nowrap focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none focus-visible:ring-inset"
        :class="activePane === t.id ? 'bg-bg text-fg' : 'bg-sunken text-muted'"
        :aria-selected="activePane === t.id"
        :tabindex="activePane === t.id ? 0 : -1"
        :data-pane="t.id"
        data-test="pane-tab"
        @click="showTab(t.id)"
      >
        {{ t.name }}
      </button>
    </div>
    <TransfersButton />
    <NewPanelButton />
  </div>
</template>
