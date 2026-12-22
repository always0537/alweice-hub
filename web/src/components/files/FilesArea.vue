<script setup lang="ts">
// The files panel (PRD-43): its file lists side by side, the main one first, each as wide as the
// user made it and all of them scrolled sideways where they do not fit; and below them what is not
// of one list: the bottom (PRD-38: how pastes and uploads go, questions, the result of a change)
// and the questions about name conflicts. On a narrow screen only the main list shows.
import { flashedPane, paneWidth, severalPanes } from '../../files/extraPanes'
import { allPanes, MAIN } from '../../files/panes'
import ConflictDialog from './ConflictDialog.vue'
import FilePanel from './FilePanel.vue'
import JobQuestions from './JobQuestions.vue'
import PaneResize from './PaneResize.vue'
import PanelFooter from './PanelFooter.vue'
</script>

<template>
  <div class="flex min-h-0 flex-1 flex-col" data-test="files-area">
    <div
      class="flex min-h-0 flex-1"
      :class="severalPanes ? 'scroll-thin overflow-x-auto overflow-y-hidden' : ''"
      data-test="files-columns"
    >
      <!-- Not `relative` while the main list is alone: its edge is then the whole panel's. -->
      <div
        v-for="pane in allPanes()"
        :key="pane.id"
        class="flex min-h-0 min-w-0 flex-col transition-colors duration-300 motion-reduce:transition-none"
        :class="[
          severalPanes
            ? 'relative w-full shrink-0 border-line md:w-(--pane-width) md:border-l'
            : 'flex-1',
          pane.id === MAIN ? '' : 'max-md:hidden',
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
    <PanelFooter scope="area" />
    <JobQuestions />
    <ConflictDialog />
  </div>
</template>
