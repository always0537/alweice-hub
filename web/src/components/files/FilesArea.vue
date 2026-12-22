<script setup lang="ts">
// The files panel (PRD-43): its file list, the main one, and below it what is not of one list: the
// bottom (PRD-38: how pastes and uploads go, questions, the result of a change) and the questions
// about name conflicts.
import { panes } from '../../files/panes'
import ConflictDialog from './ConflictDialog.vue'
import FilePanel from './FilePanel.vue'
import JobQuestions from './JobQuestions.vue'
import PanelFooter from './PanelFooter.vue'
</script>

<template>
  <div class="flex min-h-0 flex-1 flex-col" data-test="files-area">
    <FilePanel :pane="panes.main" />
    <PanelFooter scope="area" />
    <JobQuestions />
    <ConflictDialog />
  </div>
</template>
