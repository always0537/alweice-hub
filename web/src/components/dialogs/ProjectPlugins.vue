<script setup lang="ts">
// The Project plugins dialog (PRD-54): which of the installed plugins the agent of one conversation
// uses in the project it works in. A machine that cannot be asked says why instead, and is read
// once it can be. Closes when the conversation is gone.
import { computed, shallowRef, watch } from 'vue'
import type { MachineId } from '../../api'
import { machineOf, machinesState } from '../../machines'
import { insteadOfPlugins, machineNameOf } from '../../pluginView'
import { type ProjectPluginList, projectPluginsSupport } from '../../projectPlugins'
import { sessionsOf } from '../../sessions'
import { texts } from '../../texts'
import Modal from '../ui/Modal.vue'
import ProjectPluginManager from './ProjectPluginManager.vue'

const { machine, sessionId } = defineProps<{ machine: MachineId; sessionId: string }>()
const emit = defineEmits<{ close: [] }>()

const conversation = computed(
  () => sessionsOf(machine).sessions?.find((s) => s.id === sessionId) ?? null,
)
watch(
  () =>
    machine !== 'local' && machineOf(machine) === null
      ? machinesState.loaded
      : sessionsOf(machine).sessions !== null && conversation.value === null,
  (isGone) => {
    if (isGone) emit('close')
  },
  { immediate: true },
)

const notice = computed(() => insteadOfPlugins(machine, projectPluginsSupport(machine)))
const list = shallowRef<ProjectPluginList | null>(null)

const place = computed(() =>
  [
    list.value?.project?.name,
    list.value?.agent.name ?? conversation.value?.agentName,
    machine === 'local' ? null : machineNameOf(machine),
  ]
    .filter((part) => part)
    .join(' · '),
)
</script>

<template>
  <Modal :title="texts.projectPlugins" wide @close="emit('close')">
    <div class="flex flex-col gap-3">
      <p class="text-[13px] font-medium break-words" data-test="project-place">{{ place }}</p>
      <div class="flex flex-col gap-1 text-xs text-fg-2" data-test="project-about">
        <p>{{ texts.projectPluginsScope }}</p>
        <p>{{ texts.projectPluginsOutside }}</p>
      </div>
      <p
        v-if="notice !== null"
        class="text-[13px] break-words text-muted"
        role="status"
        data-test="plugins-notice"
      >
        {{ notice }}
      </p>
      <ProjectPluginManager
        v-else
        :machine="machine"
        :session-id="sessionId"
        :is-running="conversation !== null && conversation.state !== 'ended'"
        @read="list = $event"
      />
    </div>
  </Modal>
</template>
