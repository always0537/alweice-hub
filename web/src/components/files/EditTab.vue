<script setup lang="ts">
import { computed } from 'vue'
import type { MachineId } from '../../api'
import { comparing } from '../../files/edit/compare'
import { openEdit } from '../../files/edit/edits'
import { viewerKindOf } from '../../files/viewers'
import { fileModeOf } from '../../workspace/tabs'
import CompareView from './CompareView.vue'
import EditBars from './EditBars.vue'
import EditFrame from './EditFrame.vue'
import ModeSwitch from './ModeSwitch.vue'
import RenderedView from './RenderedView.vue'

const props = defineProps<{ machine: MachineId; path: string; line?: number }>()

const doc = openEdit(props.machine, props.path)
const hasModes = computed(() => viewerKindOf(props.path, 'text') !== 'text')
const middle = computed(() => {
  if (comparing(doc)) return 'compare'
  return hasModes.value && fileModeOf(props.machine, props.path) === 'view' ? 'rendered' : null
})
</script>

<template>
  <EditFrame v-bind="props">
    <template #bars="given"><EditBars :machine="machine" :path="path" :doc="given.doc" /></template>
    <template v-if="hasModes" #mode="given">
      <ModeSwitch v-bind="{ ...props, ...given }" />
    </template>
    <template v-if="middle !== null" #default="given">
      <CompareView v-if="middle === 'compare'" :machine="machine" :path="path" :doc="given.doc" />
      <RenderedView v-else v-bind="{ ...props, ...given }" />
    </template>
  </EditFrame>
</template>
