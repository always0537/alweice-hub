<script setup lang="ts">
import { computed, useTemplateRef, watch } from 'vue'
import { flashedPane, mainFits, paneShown, paneWidth, severalPanes } from '../../files/extraPanes'
import { allPanes, MAIN } from '../../files/panes'
import { transfersView } from '../../files/transfersView'
import { narrowScreen, RIGHT_PANEL_WIDTH } from '../../workspace/layout'
import ConflictDialog from './ConflictDialog.vue'
import DropHint from './DropHint.vue'
import FilePanel from './FilePanel.vue'
import JobQuestions from './JobQuestions.vue'
import PaneResize from './PaneResize.vue'
import PanelFooter from './PanelFooter.vue'
import PaneTabs from './PaneTabs.vue'
import TransfersView from './TransfersView.vue'

const covered = computed(() => transfersView.open && severalPanes.value)

const columnsEl = useTemplateRef<HTMLElement>('columns')
// Hidden, the lists have no layout: how far they are scrolled sideways is put back after.
let scrolledTo = 0
watch(covered, (now) => {
  if (now) scrolledTo = columnsEl.value?.scrollLeft ?? 0
})
watch(
  covered,
  (now) => {
    if (!now && columnsEl.value) columnsEl.value.scrollLeft = scrolledTo
  },
  { flush: 'post' },
)
</script>

<template>
  <div class="flex min-h-0 flex-1 flex-col" data-test="files-area">
    <PaneTabs v-if="narrowScreen" />
    <div
      v-show="!covered"
      ref="columns"
      class="flex min-h-0 flex-1"
      :class="severalPanes ? 'scroll-thin overflow-x-auto overflow-y-hidden' : ''"
      data-test="files-columns"
    >
      <div
        v-for="pane in allPanes()"
        v-show="paneShown(pane.id)"
        :key="pane.id"
        class="flex min-h-0 min-w-0 flex-col transition-colors duration-300 motion-reduce:transition-none"
        :class="[
          severalPanes ? 'relative shrink-0' : 'flex-1',
          pane.id !== MAIN
            ? 'w-full border-line md:w-(--pane-width) md:border-l'
            : severalPanes
              ? 'w-full md:w-[calc(var(--pane-width)-1px)]'
              : '',
          flashedPane === pane.id ? 'bg-accent-tint' : '',
        ]"
        :style="{ '--pane-width': `${paneWidth(pane.id)}px` }"
        :data-pane="pane.id"
        :data-flash="flashedPane === pane.id || undefined"
        data-test="file-pane"
      >
        <FilePanel :pane="pane" />
        <PaneResize :pane="pane.id" />
      </div>
    </div>
    <div v-if="covered" class="relative flex min-h-0 flex-1 flex-col">
      <TransfersView />
      <PaneResize v-if="mainFits >= RIGHT_PANEL_WIDTH.min" :pane="MAIN" :most="mainFits" />
    </div>
    <PanelFooter scope="area" />
    <JobQuestions />
    <ConflictDialog />
    <DropHint />
  </div>
</template>
