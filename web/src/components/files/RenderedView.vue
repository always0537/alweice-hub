<script setup lang="ts">
// What View shows of a Markdown or html file, for the middle of EditFrame: the viewer the file has
// without editing, given the text of the editor. A file too big to edit, or on a Hub that cannot,
// has no such text: the viewer then reads it by itself.
import { computed } from 'vue'
import type { MachineId } from '../../api'
import type { EditDoc } from '../../files/edit/edits'
import { fileTabEntry } from '../../files/fileTabs'
import { viewerKindOf } from '../../files/viewers'
import { fileModeOf } from '../../workspace/tabs'
import HtmlViewer from './HtmlViewer.vue'
import MarkdownViewer from './MarkdownViewer.vue'

const props = defineProps<{ machine: MachineId; path: string; line?: number; doc: EditDoc }>()

const entry = computed(() => fileTabEntry(props.machine, props.path))
const viewer = computed(() =>
  viewerKindOf(props.path, 'text') === 'html' ? HtmlViewer : MarkdownViewer,
)
const editable = computed(() => props.doc.state !== null)
</script>

<template>
  <!-- ModeSwitch may have just put the file in Edit, before the one who put this here knows. -->
  <component
    :is="viewer"
    v-if="fileModeOf(machine, path) === 'view'"
    :key="editable ? 'edited' : 'read'"
    :machine="machine"
    :path="path"
    :line="line"
    :version="entry.version"
    :doc="editable ? doc : undefined"
  />
</template>
