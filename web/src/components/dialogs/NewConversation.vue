<script setup lang="ts">
// New conversation: pick an agent and a working folder, then start (without a first message: it is
// typed in the conversation). Nothing about the folder is asked before that: one that does not
// exist is said when starting. Going back to an earlier conversation is `/resume` (PRD-48).
// The folder field offers the folders the agent last started or added a conversation in, as the
// core keeps them (PRD-36), and is filled in with the latest of them on opening and on picking
// another agent, as long as it was not touched: typed in, picked from that list or from the
// folder picker. Looking without picking is not touching. The list comes on its own; until it
// does, or when it can't be read, it counts as empty, and nothing is said. A folder given by the
// sidebar is fixed, with no list.
// Agents that are not ready are shown but cannot be picked. Starting may take a while (the core
// waits for the agent); the button stays disabled until the answer, since sending twice would
// start two conversations. Messages come from the core as it wrote them.
import { computed, onMounted, ref, watch } from 'vue'
import {
  ApiError,
  createSession,
  listAgentsWithDefault,
  listRecentFolders,
  type Agent,
} from '../../api'
import { addSession, loadOwners } from '../../sessions'
import { texts } from '../../texts'
import { openAgentSettings, ui } from '../../ui'
import { openSession } from '../../workspace/tabs'
import Btn from '../ui/Btn.vue'
import FolderField from '../ui/FolderField.vue'
import FolderPicker from '../ui/FolderPicker.vue'
import Icon from '../ui/Icon.vue'
import Modal from '../ui/Modal.vue'
import Select from '../ui/Select.vue'

// A working folder given by the sidebar's folder +: filled in and not to be changed.
const { preset = null } = defineProps<{ preset?: { cwd: string } | null }>()
const emit = defineEmits<{ close: [] }>()
// The machine the conversation starts on (PRD-33); App.vue mounts a new dialog for another one.
const machine = ui.machine

// `null` while the agents are on their way.
const agents = ref<Agent[] | null>(null)
const agentId = ref('')

const folder = ref(preset?.cwd ?? '')
const pickingFolder = ref(false)
// The agent's recent folders, latest first.
const folders = ref<string[]>([])
// The folder was typed in or picked; a new agent then leaves it as it is.
let touched = false

/** A folder picked in the folder picker. */
function onPicked(path: string) {
  pickingFolder.value = false
  touched = true
  folder.value = path
}

onMounted(async () => {
  try {
    const list = await listAgentsWithDefault(machine)
    agents.value = list.agents
    // The default agent when it can be used, otherwise the first one that can.
    const usable = list.agents.filter((a) => a.status === 'ok')
    agentId.value = (usable.find((a) => a.id === list.defaultAgentId) ?? usable[0])?.id ?? ''
  } catch {
    // Unreachable and signed out are shown by the app.
  }
})

const agentOptions = computed(() =>
  (agents.value ?? []).map((a) => ({
    id: a.id,
    label: a.status === 'ok' ? a.name : `${a.name} (${texts.status[a.status]})`,
    disabled: a.status !== 'ok',
  })),
)
const noneAvailable = computed(
  () => agents.value !== null && !agents.value.some((a) => a.status === 'ok'),
)

// Bumped on every change of agent, so an answer for an agent no longer picked is dropped.
let recentGeneration = 0

/**
 * A new agent (also the first one, as the dialog opens): its recent folders, and the latest of them
 * in the field once they came, unless it was touched or given by the sidebar.
 */
async function onAgent() {
  if (preset !== null) return
  const mine = ++recentGeneration
  folders.value = []
  // Not the last agent's folder while waiting: starting there with this agent was not asked for.
  if (!touched) folder.value = ''
  let recent: string[] = []
  try {
    recent = (await listRecentFolders(agentId.value, machine)).map((f) => f.path)
  } catch {
    // Taken as no folders, saying nothing: typing a path works as before.
  }
  if (mine !== recentGeneration) return
  folders.value = recent
  if (!touched) folder.value = recent[0] ?? ''
}
watch(agentId, onAgent)

/** Closes this dialog for Agent settings: one dialog at a time. */
function toAgentSettings() {
  emit('close')
  openAgentSettings(machine)
}

const sending = ref(false)
const message = ref('')
const canSend = computed(
  () => !sending.value && agentId.value !== '' && folder.value.trim() !== '',
)

async function send() {
  if (!canSend.value) return
  sending.value = true
  message.value = ''
  try {
    // No first message: the conversation opens and you write in it.
    const added = await createSession(agentId.value, folder.value, '', machine)
    await loadOwners()
    addSession(added, machine)
    emit('close')
    openSession(machine, added.id)
  } catch (e) {
    // What was typed stays, to fix and send again.
    if (e instanceof ApiError) message.value = texts.couldntStartConversation(e.message)
  } finally {
    sending.value = false
  }
}

const label = 'mb-1.5 block text-[13px] font-medium text-fg-2'
</script>

<template>
  <Modal :title="texts.newConversation" @close="emit('close')">
    <p v-if="agents === null" class="text-[13px] text-muted" data-test="agents-loading">
      {{ texts.loading }}
    </p>

    <div
      v-else-if="noneAvailable"
      class="flex flex-col items-start gap-3"
      data-test="no-available-agents"
    >
      <p class="text-[13.5px] text-fg-2">{{ texts.noAvailableAgents }}</p>
      <Btn variant="primary" @click="toAgentSettings">{{ texts.agentSettings }}</Btn>
    </div>

    <form
      v-else
      id="new-conversation-form"
      class="flex flex-col gap-4"
      data-test="new-conversation-form"
      @submit.prevent="send"
    >
      <div>
        <span id="new-conversation-agent-label" :class="label">{{ texts.fieldAgent }}</span>
        <Select
          id="new-conversation-agent"
          v-model="agentId"
          :options="agentOptions"
          labelledby="new-conversation-agent-label"
        />
      </div>

      <div>
        <label for="new-conversation-folder" :class="label">{{ texts.fieldWorkingFolder }}</label>
        <div class="flex gap-1.5">
          <FolderField
            id="new-conversation-folder"
            v-model="folder"
            :folders="folders"
            :placeholder="texts.workingFolderPlaceholder"
            :readonly="preset !== null"
            @input="touched = true"
            @pick="touched = true"
          />
          <button
            v-if="preset === null"
            type="button"
            class="inline-grid size-8 shrink-0 place-items-center rounded-lg border border-line text-muted hover:bg-sunken hover:text-fg"
            :aria-label="texts.browseFolders"
            :data-tip="texts.browseFolders"
            data-test="browse-working-folder"
            @click="pickingFolder = true"
          >
            <Icon name="folder" :size="15" />
          </button>
        </div>
        <FolderPicker
          v-if="pickingFolder"
          :start="folder"
          :machine="machine"
          @close="pickingFolder = false"
          @pick="onPicked"
        />
      </div>

      <p
        v-if="message"
        class="rounded-lg border border-error-border bg-error-tint px-3 py-2 text-[13px] text-error"
        role="alert"
        data-test="start-error"
      >
        {{ message }}
      </p>
    </form>

    <template #footer>
      <Btn variant="quiet" @click="emit('close')">{{ texts.cancel }}</Btn>
      <Btn
        v-if="agents !== null && !noneAvailable"
        type="submit"
        form="new-conversation-form"
        variant="primary"
        :disabled="!canSend"
        data-test="start-conversation"
      >
        {{ sending ? texts.starting : texts.startConversation }}
      </Btn>
    </template>
  </Modal>
</template>
