<script setup lang="ts">
// The Project plugins dialog (PRD-54): which of the installed plugins the agent of one conversation
// uses in the project it works in. A machine that cannot be asked says why instead, and is read
// once it can be. Closes when the conversation is gone. Below the list, out of its way, is the
// button that restarts the conversation when it runs with other switches than are set now.
import { computed, nextTick, onBeforeUnmount, shallowRef, useTemplateRef, watch } from 'vue'
import type { MachineId } from '../../api'
import { machineOf, machinesState } from '../../machines'
import { insteadOfPlugins, machineNameOf, waitingButton } from '../../pluginView'
import { pluginsSupport } from '../../plugins'
import { type ProjectPluginList, projectPluginsSupport } from '../../projectPlugins'
import { clearNote, restartBlock, restartSession, restartState } from '../../restart'
import { sessionsOf } from '../../sessions'
import { texts } from '../../texts'
import { ui } from '../../ui'
import Btn from '../ui/Btn.vue'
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

const isRunning = computed(
  () => conversation.value !== null && conversation.value.state !== 'ended',
)

const notice = computed(() => insteadOfPlugins(machine, projectPluginsSupport(machine)))
const scope = computed(() =>
  pluginsSupport(machine, 'plugin-settings') === 'outdated'
    ? texts.projectPluginsScope
    : texts.projectPluginsScopeTerminal,
)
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

const restarted = computed(() => restartState(machine, sessionId))
onBeforeUnmount(() => {
  // Also taken off the page by locking, which does not close it.
  const isOpen = ui.dialog === 'projectPlugins' && ui.session === sessionId && ui.machine === machine
  if (!isOpen) clearNote(machine, sessionId)
})
/** What is below the list: the button, and what is said beside it; `null` for nothing. */
const footer = computed(() => {
  if (notice.value !== null || conversation.value === null) return null
  const { restarting, error, note } = restarted.value
  if (restarting) {
    return { button: texts.restarting, text: '', error: '', why: null, disabled: false }
  }
  if (!isRunning.value) {
    // Only what a restart left ended is resumed from here.
    if (error === '') return null
    return { button: texts.tryAgain, text: '', error, why: null, disabled: false }
  }
  if (!list.value?.restart) {
    return note === '' ? null : { button: null, text: '', error: note, why: null, disabled: false }
  }
  const block = restartBlock(machine, sessionId)
  return {
    button: texts.restartConversation,
    text: error === '' ? texts.restartToUse : '',
    error: error || note,
    why: block === null || block === 'loading' ? null : texts.restartBlock[block],
    disabled: block !== null,
  }
})

const modal = useTemplateRef('modal')
const restartEl = useTemplateRef<InstanceType<typeof Btn>>('restart')
// The button goes with the focus: before the page is updated, while it still has it.
watch(
  () => !footer.value?.button,
  async (isGone) => {
    const button: Element | undefined = restartEl.value?.$el
    if (!isGone || button === undefined || button !== document.activeElement) return
    await nextTick()
    modal.value?.focusClose()
  },
)
</script>

<template>
  <Modal ref="modal" :title="texts.projectPlugins" wide @close="emit('close')">
    <div class="flex flex-col gap-3">
      <p class="text-[13px] font-medium break-words" data-test="project-place">{{ place }}</p>
      <div class="flex flex-col gap-1 text-xs text-fg-2" data-test="project-about">
        <p>{{ scope }}</p>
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
        @read="list = $event"
      />
    </div>
    <template v-if="footer !== null" #footer>
      <div class="flex min-w-0 flex-1 flex-wrap items-center justify-end gap-x-3 gap-y-2">
        <div
          class="scroll-thin max-h-32 min-w-0 flex-[1_1_180px] overflow-y-auto text-[13px] break-words"
        >
          <p v-if="footer.text" role="status" data-test="restart-text">{{ footer.text }}</p>
          <p
            v-if="footer.error"
            class="whitespace-pre-line text-error"
            role="alert"
            data-test="restart-error"
          >
            {{ footer.error }}
          </p>
          <p v-if="footer.why" id="restart-why" class="text-fg-2" data-test="restart-why">
            {{ footer.why }}
          </p>
        </div>
        <Btn
          v-if="footer.button"
          ref="restart"
          size="sm"
          :class="waitingButton"
          :disabled="footer.disabled"
          :aria-disabled="restarted.restarting || undefined"
          :aria-describedby="footer.why ? 'restart-why' : undefined"
          data-test="restart-conversation"
          @click="restartSession(machine, sessionId)"
        >
          {{ footer.button }}
        </Btn>
      </div>
    </template>
  </Modal>
</template>
