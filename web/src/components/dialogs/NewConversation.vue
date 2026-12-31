<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import {
  ApiError,
  createSession,
  listAgentsWithDefault,
  listRecentFolders,
  reasonOf,
  terminalOptions,
  type Agent,
  type TerminalOptions,
} from '../../api'
import { machineOf } from '../../machines'
import { addSession, loadOwners } from '../../sessions'
import { openTerminal, startTerminal, terminalsOf } from '../../terminals'
import { texts } from '../../texts'
import { openAgentSettings, ui, type NewPreset } from '../../ui'
import { openSession } from '../../workspace/tabs'
import Btn from '../ui/Btn.vue'
import FolderField from '../ui/FolderField.vue'
import FolderPicker from '../ui/FolderPicker.vue'
import Icon from '../ui/Icon.vue'
import Modal from '../ui/Modal.vue'
import Select from '../ui/Select.vue'

const { preset = null } = defineProps<{ preset?: NewPreset | null }>()
const emit = defineEmits<{ close: [] }>()
const machine = ui.machine

const TERMINAL = 'terminal'
const hasTerminals = computed(() => terminalsOf(machine).supported)
const outdatedText = computed(() => {
  const view = machineOf(machine)
  return texts.terminalsOutdated(view?.name ?? machine, view?.remoteVersion ?? texts.versionUnknown)
})

const agents = ref<Agent[] | null>(null)
const choice = ref('')
const isTerminal = computed(() => choice.value === TERMINAL)
const isFolderFixed = preset?.cwd !== undefined

const folder = ref(preset?.cwd ?? '')
const pickingFolder = ref(false)
const folders = ref<string[]>([])
let touched = false

function onPicked(path: string) {
  pickingFolder.value = false
  touched = true
  folder.value = path
}

onMounted(async () => {
  if (preset?.terminal && hasTerminals.value) choice.value = TERMINAL
  try {
    const list = await listAgentsWithDefault(machine)
    agents.value = list.agents
    if (isTerminal.value) return
    const usable = list.agents.filter((a) => a.status === 'ok')
    const agent = usable.find((a) => a.id === list.defaultAgentId) ?? usable[0]
    choice.value = agent?.id ?? (hasTerminals.value ? TERMINAL : '')
  } catch {
  }
})

const choices = computed(() => [
  ...(agents.value ?? []).map((a) => ({
    id: a.id,
    label: a.status === 'ok' ? a.name : `${a.name} (${texts.status[a.status]})`,
    disabled: a.status !== 'ok',
  })),
  { id: TERMINAL, label: texts.terminal, disabled: !hasTerminals.value },
])
const isLoading = computed(() => agents.value === null && !isTerminal.value)
const noneAvailable = computed(() => !isLoading.value && choice.value === '')

const shells = ref<TerminalOptions['shells']>([])
const shell = ref('')
const cantReadShells = ref(false)
const shellOptions = computed(() => shells.value.map(({ id, name }) => ({ id, label: name })))

async function readOptions(): Promise<TerminalOptions | null> {
  try {
    return await terminalOptions(machine)
  } catch {
    return null
  }
}

function takeShells(options: TerminalOptions | null) {
  shells.value = options?.shells ?? []
  const listed = (id: string | null | undefined) => shells.value.find((s) => s.id === id)
  const picked = listed(shell.value) ?? listed(options?.lastShell) ?? shells.value[0]
  shell.value = picked?.id ?? ''
  cantReadShells.value = picked === undefined
}

async function agentFolders(): Promise<{ path: string }[]> {
  try {
    return await listRecentFolders(choice.value, machine)
  } catch {
    return []
  }
}

let recentGeneration = 0

function fillFolders(recent: string[]) {
  if (isFolderFixed) return
  folders.value = recent
  if (!touched) folder.value = recent[0] ?? ''
}

async function onChoice() {
  const mine = ++recentGeneration
  message.value = ''
  fillFolders([])
  if (isTerminal.value) {
    const options = await readOptions()
    if (mine !== recentGeneration) return
    takeShells(options)
    fillFolders((options?.folders ?? []).map((f) => f.path))
  } else if (!isFolderFixed) {
    const recent = await agentFolders()
    if (mine === recentGeneration) fillFolders(recent.map((f) => f.path))
  }
}
watch(choice, onChoice)

function toAgentSettings() {
  emit('close')
  openAgentSettings(machine)
}

const sending = ref(false)
const message = ref('')
const canSend = computed(
  () =>
    !sending.value &&
    choice.value !== '' &&
    folder.value.trim() !== '' &&
    (!isTerminal.value || shell.value !== ''),
)

async function startConversation() {
  try {
    const added = await createSession(choice.value, folder.value, '', machine)
    await loadOwners()
    addSession(added, machine)
    emit('close')
    openSession(machine, added.id)
  } catch (e) {
    if (e instanceof ApiError) message.value = texts.couldntStartConversation(e.message)
  }
}

async function startShell() {
  try {
    const started = await startTerminal(machine, shell.value, folder.value)
    emit('close')
    openTerminal(machine, started.id)
  } catch (e) {
    message.value = reasonOf(e)
    if (e instanceof ApiError && e.code === 'SHELL_NOT_FOUND') takeShells(await readOptions())
  }
}

async function send() {
  if (!canSend.value) return
  sending.value = true
  message.value = ''
  await (isTerminal.value ? startShell() : startConversation())
  sending.value = false
}

const label = 'mb-1.5 block text-[13px] font-medium text-fg-2'
</script>

<template>
  <Modal :title="texts.newDialog" @close="emit('close')">
    <p v-if="isLoading" class="text-[13px] text-muted" data-test="agents-loading">
      {{ texts.loading }}
    </p>

    <div
      v-else-if="noneAvailable"
      class="flex flex-col items-start gap-3"
      data-test="no-available-agents"
    >
      <p class="text-[13.5px] text-fg-2">{{ texts.noAvailableAgents }}</p>
      <p class="text-[13px] text-muted" data-test="terminals-outdated">{{ outdatedText }}</p>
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
        <span id="new-conversation-agent-label" :class="label">{{ texts.fieldAgentOrTerminal }}</span>
        <Select
          id="new-conversation-agent"
          v-model="choice"
          :options="choices"
          labelledby="new-conversation-agent-label"
        />
        <p v-if="!hasTerminals" class="mt-1.5 text-xs text-muted" data-test="terminals-outdated">
          {{ outdatedText }}
        </p>
      </div>

      <div v-if="isTerminal && shells.length > 1">
        <span id="new-conversation-shell-label" :class="label">{{ texts.fieldShell }}</span>
        <Select
          id="new-conversation-shell"
          v-model="shell"
          :options="shellOptions"
          labelledby="new-conversation-shell-label"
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
            :readonly="isFolderFixed"
            @input="touched = true"
            @pick="touched = true"
          />
          <button
            v-if="!isFolderFixed"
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

      <p v-if="isTerminal && cantReadShells" class="text-[13px] text-error" role="alert" data-test="shells-error">
        {{ texts.cantReadShells }}
      </p>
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
        v-if="!isLoading && !noneAvailable"
        type="submit"
        form="new-conversation-form"
        variant="primary"
        :disabled="!canSend"
        data-test="start-conversation"
      >
        {{ sending ? texts.starting : texts.start }}
      </Btn>
    </template>
  </Modal>
</template>
