<script setup lang="ts">
// New conversation: pick an agent and a working folder, then either start a new conversation
// (without a first message: it is typed in the conversation) or put one of the agent's earlier
// conversations in that folder on Hub's list. The earlier ones are listed once both are filled
// in, and again when either changes.
// Agents that are not ready are shown but cannot be picked. Starting may take a while (the core
// waits for the agent); the button stays disabled until the answer, since sending twice would
// start two conversations. Messages come from the core as it wrote them.
import { computed, onMounted, ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import {
  ApiError,
  createSession,
  importSession,
  listAgentsWithDefault,
  listExisting,
  type Agent,
  type ExistingSession,
  type Session,
} from '../../api'
import { addSession, sessionRoute } from '../../sessions'
import { texts } from '../../texts'
import { openAgentSettings, ui } from '../../ui'
import Btn from '../ui/Btn.vue'
import FolderPicker from '../ui/FolderPicker.vue'
import Icon from '../ui/Icon.vue'
import Modal from '../ui/Modal.vue'
import Select from '../ui/Select.vue'

// A working folder given by the sidebar's folder +: filled in and not to be changed.
const { preset = null } = defineProps<{ preset?: { cwd: string } | null }>()
const emit = defineEmits<{ close: [] }>()
const router = useRouter()
// The machine the conversation starts on (PRD-33); App.vue mounts a new dialog for another one.
const machine = ui.machine

// `null` while the agents are on their way.
const agents = ref<Agent[] | null>(null)
const agentId = ref('')
// The working folder used last, kept in this browser to fill in next time; one per machine, as
// another machine's folders are its own.
const LAST_FOLDER_KEY =
  machine === 'local' ? 'alweice-hub.lastWorkingFolder' : `alweice-hub.lastWorkingFolder.${machine}`
function lastFolder(): string {
  try {
    return localStorage.getItem(LAST_FOLDER_KEY) ?? ''
  } catch {
    return ''
  }
}
function rememberFolder(path: string) {
  try {
    localStorage.setItem(LAST_FOLDER_KEY, path)
  } catch {
    // Storage off (private window): nothing to remember.
  }
}

const folder = ref(preset?.cwd ?? lastFolder())
const pickingFolder = ref(false)

/** A folder picked in the picker: filled in and listed, like leaving the field. */
function onPicked(path: string) {
  pickingFolder.value = false
  folder.value = path
  forget()
  onFolderChange()
}
/** The conversation picked: `''` for a new one, otherwise an earlier one's `agentSessionId`. */
const picked = ref('')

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
const agent = computed(() => agents.value?.find((a) => a.id === agentId.value))

// The earlier conversations, for the agent and folder they were listed for.
const listed = ref<{ agent: Agent; folder: string; sessions: ExistingSession[] } | null>(null)
const listing = ref(false)
const listMessage = ref('')
// Bumped on every listing and every change of agent or folder, so an answer for an agent or
// folder no longer filled in is dropped.
let generation = 0
// The agent and folder last listed (or being listed); empty once either changed.
let listedFor = ''
const target = () => `${agentId.value}\n${folder.value}`

/** Forgets what was listed: it was for another agent or folder. */
function forget() {
  generation++
  listedFor = ''
  listed.value = null
  listing.value = false
  listMessage.value = ''
  picked.value = ''
}

async function list() {
  forget()
  const which = agent.value
  // Sent as typed: the core checks and normalizes it.
  const cwd = folder.value
  if (!which || cwd.trim() === '') return
  const mine = generation
  listedFor = target()
  listing.value = true
  try {
    const sessions = await listExisting(which.id, cwd, machine)
    if (mine === generation) listed.value = { agent: which, folder: cwd, sessions }
  } catch (e) {
    if (mine !== generation || !(e instanceof ApiError)) return
    listMessage.value =
      e.status === 502 && e.code === 'LIST_FAILED'
        ? texts.listConversationsFailed(which.name, e.message)
        : e.message
  } finally {
    if (mine === generation) listing.value = false
  }
}

// A new agent lists again (with the folder given by the sidebar, as soon as the dialog opens).
watch(agentId, list)

/** Leaving the folder field lists again, unless that folder is already listed (after Enter). */
function onFolderChange() {
  if (target() !== listedFor) void list()
}

/** Enter in the folder lists rather than submitting the form. */
function onFolderEnter(e: KeyboardEvent) {
  if (e.isComposing) return
  e.preventDefault()
  void list()
}

/** Closes this dialog for Agent settings: one dialog at a time. */
function toAgentSettings() {
  emit('close')
  openAgentSettings(machine)
}

function when(updatedAt: number | null): string | undefined {
  return updatedAt === null ? undefined : new Date(updatedAt * 1000).toLocaleString()
}

const conversationOptions = computed(() => [
  { id: '', label: texts.newConversation },
  ...(listed.value?.sessions ?? []).map((s) => ({
    id: s.agentSessionId,
    label: s.title || texts.untitledConversation,
    description: [when(s.updatedAt), s.added ? texts.added : undefined]
      .filter((part) => part !== undefined)
      .join(' · ') || undefined,
    disabled: s.added,
  })),
])

const existingStatus = computed(() => {
  if (listing.value) return { text: texts.lookingForEarlier, error: false }
  if (listMessage.value) return { text: listMessage.value, error: true }
  if (listed.value && listed.value.sessions.length === 0) {
    return { text: texts.noEarlier(listed.value.agent.name, listed.value.folder), error: false }
  }
  return null
})

const sending = ref(false)
const message = ref('')
const isNew = computed(() => picked.value === '')
const canSend = computed(
  () =>
    !sending.value &&
    agentId.value !== '' &&
    (isNew.value ? folder.value.trim() !== '' : listed.value !== null),
)

async function send() {
  if (!canSend.value) return
  sending.value = true
  message.value = ''
  try {
    let added: Session
    if (isNew.value) {
      // No first message: the conversation opens and you write in it.
      added = await createSession(agentId.value, folder.value, '', machine)
    } else {
      const from = listed.value!
      added = await importSession(from.agent.id, picked.value, from.folder, machine)
    }
    if (preset === null) rememberFolder(added.cwd)
    addSession(added, machine)
    emit('close')
    await router.push(sessionRoute(machine, added.id))
  } catch (e) {
    // What was typed stays, to fix and send again.
    if (!(e instanceof ApiError)) return
    if (isNew.value) message.value = texts.couldntStartConversation(e.message)
    else if (e.status === 502 && e.code === 'LIST_FAILED')
      message.value = texts.listConversationsFailed(listed.value!.agent.name, e.message)
    else message.value = e.message
  } finally {
    sending.value = false
  }
}

const input =
  'h-9 w-full min-w-0 rounded-lg border border-line bg-bg px-3 font-mono text-[13px] text-fg placeholder:text-faint focus:border-accent focus:outline-none read-only:bg-sunken read-only:text-fg-2'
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
          <input
            id="new-conversation-folder"
            v-model="folder"
            :class="input"
            :placeholder="texts.workingFolderPlaceholder"
            :readonly="preset !== null"
            spellcheck="false"
            @input="forget"
            @change="onFolderChange"
            @keydown.enter="onFolderEnter"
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

      <div>
        <div class="mb-1.5 flex items-center justify-between gap-2">
          <span id="new-conversation-pick-label" class="text-[13px] font-medium text-fg-2">
            {{ texts.conversationField }}
          </span>
        </div>
        <Select
          id="new-conversation-pick"
          v-model="picked"
          :options="conversationOptions"
          labelledby="new-conversation-pick-label"
        />
        <p
          v-if="existingStatus"
          class="mt-1.5 text-xs"
          :class="existingStatus.error ? 'text-error' : 'text-muted'"
          :role="existingStatus.error ? 'alert' : 'status'"
          data-test="existing-status"
        >
          {{ existingStatus.text }}
        </p>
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
      <template v-if="agents !== null && !noneAvailable">
        <Btn
          v-if="isNew"
          type="submit"
          form="new-conversation-form"
          variant="primary"
          :disabled="!canSend"
          data-test="start-conversation"
        >
          {{ sending ? texts.starting : texts.startConversation }}
        </Btn>
        <Btn
          v-else
          type="submit"
          form="new-conversation-form"
          variant="primary"
          :disabled="!canSend"
          data-test="add-conversation"
        >
          {{ texts.addConversation }}
        </Btn>
      </template>
    </template>
  </Modal>
</template>
