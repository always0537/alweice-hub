<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, useTemplateRef, watch } from 'vue'
import {
  addAgent,
  ApiError,
  listAgentsWithDefault,
  setDefaultAgent,
  listKinds,
  removeAgent,
  removeAgentAndWorkers,
  renameAgent,
  scanAgents,
  type Agent,
  type AgentKind,
  type MachineId,
  type ScanResult,
  type TeamFailure,
} from '../../api'
import { onAgentEvent } from '../../events'
import { reloadSessions, removeSessions, sessionsOf } from '../../sessions'
import {
  agentsAsked,
  agentsRead,
  removedAgents,
  signInOf,
  startSignIn,
  watchSignIns,
  type SignInView,
} from '../../signIns'
import { hasTeams, leadsOtherAgents } from '../../teams'
import { texts } from '../../texts'
import { ui } from '../../ui'
import AgentLogo from '../ui/AgentLogo.vue'
import Btn from '../ui/Btn.vue'
import FolderPicker from '../ui/FolderPicker.vue'
import Icon from '../ui/Icon.vue'
import Select from '../ui/Select.vue'
import TeamFailures from '../ui/TeamFailures.vue'
import WorkersChoice from '../ui/WorkersChoice.vue'
import AutoCompact from './AutoCompact.vue'
import SignInSteps from './SignInSteps.vue'

const { machine, isHidden = false } = defineProps<{ machine: MachineId; isHidden?: boolean }>()

const isApiError = (e: unknown): e is ApiError => e instanceof ApiError

const agents = ref<Agent[] | null>(null)
const defaultId = ref<string | null>(null)
const listFailed = ref(false)

let unmounted = false
let listing = 0
let telling = false

async function loadAgents({ background = false } = {}) {
  const mine = ++listing
  if (!background) {
    telling = true
    listFailed.value = false
  }
  const asked = agentsAsked()
  try {
    const list = await listAgentsWithDefault(machine)
    if (mine !== listing || unmounted) return
    telling = false
    listFailed.value = false
    agents.value = list.agents
    defaultId.value = list.defaultAgentId
    agentsRead(machine, list.agents, asked)
  } catch (e) {
    if (mine !== listing) return
    if (isApiError(e) && (telling || agents.value === null)) listFailed.value = true
    telling = false
  }
}

async function toggleDefault(agent: Agent) {
  const next = defaultId.value === agent.id ? null : agent.id
  try {
    await setDefaultAgent(next, machine)
    defaultId.value = next
  } catch (e) {
    if (isApiError(e)) await loadAgents()
  }
}

const scan = ref<ScanResult | null>(null)
const scanFailed = ref(false)
const scanning = ref(false)

async function runScan() {
  scanning.value = true
  scanFailed.value = false
  try {
    scan.value = await scanAgents(machine)
  } catch (e) {
    if (isApiError(e)) scanFailed.value = true
  } finally {
    scanning.value = false
  }
}

const kinds = ref<AgentKind[]>([])

async function loadKinds() {
  try {
    kinds.value = await listKinds(machine)
  } catch {
  }
}

let stopSignIns: ((closed: boolean) => void) | null = null
const stopAccounts = onAgentEvent((e) => {
  if (e.type === 'agent.account' && e.machine === machine) void loadAgents({ background: true })
})

onMounted(() => {
  loadAgents()
  loadKinds()
  runScan()
  stopSignIns = watchSignIns(machine, () => void loadAgents({ background: true }))
})
onBeforeUnmount(() => {
  unmounted = true
  stopAccounts()
  const isOpen = ui.dialog === 'settings' && ui.section === 'agents' && ui.machine === machine
  stopSignIns?.(!isOpen)
})

const views = computed(
  () => new Map((agents.value ?? []).map((a) => [a.id, signInOf(machine, a.id)])),
)
const removed = computed(() => removedAgents(machine))
const steps = new Map<string, InstanceType<typeof SignInSteps>>()
const signInButtons = new Map<string, InstanceType<typeof Btn>>()

function keep<T>(map: Map<string, T>, id: string, el: unknown) {
  if (el) map.set(id, el as T)
  else map.delete(id)
}

const canSignIn = (agent: Agent) => agent.status === 'ok' || agent.status === 'not_signed_in'
const signInButtonOf = (id: string) => signInButtons.get(id)?.$el as HTMLElement | undefined

function signInTo(agent: Agent) {
  // Safari gives a button no focus when it is clicked, and the steps take it from there.
  signInButtonOf(agent.id)?.focus()
  void startSignIn(machine, agent.id)
}

function focusTarget(old: SignInView | null, view: SignInView | null) {
  if (old?.state === view?.state) return null
  switch (view?.state) {
    case undefined:
    case 'succeeded':
      return 'button'
    case 'failed':
    case 'timed_out':
      return 'retry'
    case 'paste_code':
      return old?.state === 'checking' && view!.incomplete ? 'field' : 'block'
    default:
      return 'block'
  }
}

// Before the page changes: once the button pressed is gone, the browser has dropped the focus.
watch(views, async (now, before) => {
  const moves: [string, NonNullable<ReturnType<typeof focusTarget>>][] = []
  for (const [id, view] of now) {
    const target = focusTarget(before.get(id) ?? null, view)
    const button = signInButtonOf(id)
    const held =
      steps.get(id)?.hasFocus() || (!!button && button === document.activeElement)
    if (target && held) moves.push([id, target])
  }
  if (moves.length === 0) return
  await nextTick()
  for (const [id, target] of moves) {
    const block = steps.get(id)
    if (target === 'button') signInButtonOf(id)?.focus()
    else if (target !== 'block') block?.focusOn(target)
    if (document.activeElement === document.body) block?.focusOn('block')
  }
})

function folderText(agent: Agent) {
  return agent.isDefaultDir ? agent.dirPath + texts.defaultSuffix : agent.dirPath
}

const addKind = ref('')
const addFolder = ref('')
const pickingFolder = ref(false)
const addName = ref('')
const addBusy = ref(false)
const addErrors = ref({ kind: '', folder: '', name: '' })

watch(kinds, (list) => {
  if (!list.some((k) => k.kind === addKind.value)) addKind.value = list[0]?.kind ?? ''
})

const kindOptions = computed(() => kinds.value.map((k) => ({ id: k.kind, label: k.kindName })))
const chosenKind = computed(() => kinds.value.find((k) => k.kind === addKind.value))
function suggestionPath(c: { dir: string | null; label: string }): string {
  return c.dir ?? c.label.replace(/\s*\(default\)$/, '')
}

const suggestions = computed(() =>
  (scan.value?.candidates ?? []).filter((c) => c.kind === addKind.value),
)

function placeAddError(e: ApiError) {
  const errors = { kind: '', folder: '', name: '' }
  if (e.code === 'INVALID_NAME' || e.code === 'DUPLICATE_NAME') errors.name = e.message
  else if ((e.code.startsWith('DIR_') || e.code === 'DUPLICATE_DIR') && chosenKind.value?.customDir)
    errors.folder = e.message
  else errors.kind = e.message
  addErrors.value = errors
}

async function submitAdd() {
  if (addBusy.value || !addKind.value) return
  addBusy.value = true
  const folder = chosenKind.value?.customDir ? addFolder.value.trim() : ''
  try {
    await addAgent(addKind.value, folder === '' ? null : folder, addName.value, machine)
    addFolder.value = ''
    addName.value = ''
    addErrors.value = { kind: '', folder: '', name: '' }
    await Promise.all([loadAgents(), reloadSessions(machine)])
  } catch (e) {
    if (isApiError(e)) placeAddError(e)
  } finally {
    addBusy.value = false
  }
}

const renamingId = ref<string | null>(null)
const renameText = ref('')
const renameError = ref('')
const renameInput = ref<HTMLInputElement[]>([])

async function startRename(agent: Agent) {
  removingId.value = null
  renamingId.value = agent.id
  renameText.value = agent.name
  renameError.value = ''
  await nextTick()
  renameInput.value[0]?.focus()
}

function cancelRename() {
  renamingId.value = null
}

async function saveRename(agent: Agent) {
  try {
    await renameAgent(agent.id, renameText.value, machine)
    renamingId.value = null
    await loadAgents()
  } catch (e) {
    if (!isApiError(e)) return
    if (e.code === 'NOT_FOUND') {
      renamingId.value = null
      await loadAgents()
    } else {
      renameError.value = e.message
    }
  }
}

const removingId = ref<string | null>(null)
const removeBusy = ref(false)
const removeError = ref('')
const removesWorkers = ref(false)
const notRemoved = ref<TeamFailure[]>([])

function leadsWorkersOfOthers(agent: Agent): boolean {
  const sessions = sessionsOf(machine).sessions ?? []
  return (
    hasTeams() &&
    sessions.some((s) => s.agentId === agent.id && leadsOtherAgents({ machine, session: s }))
  )
}

async function removeWithChoice(agent: Agent): Promise<TeamFailure[]> {
  if (leadsWorkersOfOthers(agent) && removesWorkers.value) {
    return removeAgentAndWorkers(machine, agent.id)
  }
  await removeAgent(agent.id, machine)
  return []
}

function sessionIdsOf(agent: Agent): string[] {
  return (sessionsOf(machine).sessions ?? []).filter((s) => s.agentId === agent.id).map((s) => s.id)
}

function removeText(agent: Agent): string {
  const parts = [texts.removeAgentConfirm(agent.name, agent.dirPath)]
  const ids = new Set(sessionIdsOf(agent))
  if (ids.size > 0) parts.push(texts.removeAgentConversations(ids.size))
  const running = (sessionsOf(machine).sessions ?? []).filter(
    (s) => ids.has(s.id) && s.state !== 'ended',
  ).length
  if (running > 0) parts.push(texts.removeAgentRunning(running))
  return parts.join(' ')
}

function askRemove(agent: Agent) {
  renamingId.value = null
  removeError.value = ''
  removesWorkers.value = false
  notRemoved.value = []
  removingId.value = agent.id
}

const addButton = useTemplateRef<InstanceType<typeof Btn>>('addButton')

async function afterRemove(agent: Agent) {
  removingId.value = null
  removeSessions(sessionIdsOf(agent), machine)
  await Promise.all([loadAgents(), reloadSessions(machine)])
  await nextTick()
  ;(addButton.value?.$el as HTMLElement | undefined)?.focus()
}

async function confirmRemove(agent: Agent) {
  if (removeBusy.value) return
  removeBusy.value = true
  removeError.value = ''
  notRemoved.value = []
  try {
    notRemoved.value = await removeWithChoice(agent)
    if (notRemoved.value.length === 0) await afterRemove(agent)
  } catch (e) {
    if (!isApiError(e)) return
    if (e.code === 'NOT_FOUND') {
      await afterRemove(agent)
    } else {
      removeError.value = e.message
    }
  } finally {
    removeBusy.value = false
  }
}

const statusColor = (agent: Agent) => (agent.status === 'ok' ? 'text-idle' : 'text-error')

const input =
  'h-8 w-full min-w-0 rounded-lg border border-line bg-bg px-2.5 text-[13px] text-fg placeholder:text-faint focus:border-accent focus:outline-none'
const label = 'mb-1 block text-xs font-medium text-muted'
const browseBtn =
  'inline-grid size-8 shrink-0 place-items-center rounded-lg border border-line text-muted hover:bg-sunken hover:text-fg'
const fieldError = 'mt-1 text-xs text-error'
const section = 'rounded-xl border border-line bg-sunken p-4'
const heading = 'flex-1 text-[13px] font-semibold'
</script>

<template>
  <div v-show="!isHidden" class="flex flex-col gap-5">
    <section :class="section" data-test="scan">
      <div class="mb-2 flex items-center gap-2">
        <h3 :class="heading">{{ texts.detectedClis }}</h3>
        <Btn size="sm" variant="quiet" :disabled="scanning" @click="runScan">
          {{ texts.scanAgain }}
        </Btn>
      </div>
      <p v-if="scanning && !scan" class="text-[13px] text-muted" data-test="scan-loading">
        {{ texts.loading }}
      </p>
      <p v-else-if="scanFailed" class="text-[13px] text-error" data-test="scan-failed">
        {{ texts.unreachable }}
      </p>
      <p
        v-else-if="scan && scan.clis.length === 0"
        class="text-[13px] text-muted"
        data-test="no-cli"
      >
        {{ texts.noAgentFound }}
      </p>
      <ul v-else-if="scan" class="flex flex-col gap-1.5">
        <li
          v-for="cli in scan.clis"
          :key="cli.kind"
          class="flex min-w-0 items-center gap-2 text-[13px]"
          data-test="cli"
        >
          <AgentLogo :kind="cli.kind" />
          <span class="shrink-0 font-medium">{{ cli.kindName }}</span>
          <span class="min-w-0 flex-1 truncate font-mono text-xs text-muted" :data-tip="cli.path">
            {{ cli.path }}
          </span>
          <span class="shrink-0 font-mono text-xs text-muted">
            {{ cli.version ?? texts.versionUnknown }}
          </span>
        </li>
      </ul>
    </section>

    <form :class="section" data-test="add-form" @submit.prevent="submitAdd">
      <h3 :class="[heading, 'mb-3']">{{ texts.addAnAgent }}</h3>
      <div class="flex flex-col gap-3">
        <div>
          <span id="add-type-label" :class="label">{{ texts.fieldType }}</span>
          <Select
            id="add-type"
            v-model="addKind"
            :options="kindOptions"
            labelledby="add-type-label"
          />
          <p v-if="addErrors.kind" :class="fieldError" role="alert" data-test="kind-error">
            {{ addErrors.kind }}
          </p>
        </div>
        <div v-if="chosenKind?.customDir">
          <label for="add-folder" :class="label">{{ texts.configFolder }}</label>
          <div class="flex gap-1.5">
            <input
              id="add-folder"
              v-model="addFolder"
              :class="[input, 'font-mono']"
              :placeholder="texts.configFolderPlaceholder"
              spellcheck="false"
            />
            <button
              type="button"
              :class="browseBtn"
              :aria-label="texts.browseFolders"
              :data-tip="texts.browseFolders"
              data-test="browse-config-folder"
              @click="pickingFolder = true"
            >
              <Icon name="folder" :size="15" />
            </button>
          </div>
          <div v-if="suggestions.length" class="mt-1.5 flex flex-wrap items-center gap-1">
            <span class="text-xs text-muted">{{ texts.suggestions }}:</span>
            <Btn
              v-for="c in suggestions"
              :key="c.label"
              size="sm"
              data-test="suggestion"
              @click="addFolder = suggestionPath(c)"
            >
              {{ c.label }}
            </Btn>
          </div>
          <p v-if="addErrors.folder" :class="fieldError" role="alert" data-test="folder-error">
            {{ addErrors.folder }}
          </p>
        </div>
        <div class="flex items-start gap-2">
          <div class="min-w-0 flex-1">
            <label for="add-name" :class="label">{{ texts.fieldName }}</label>
            <input
              id="add-name"
              v-model="addName"
              :class="input"
              :placeholder="texts.namePlaceholder"
            />
            <p v-if="addErrors.name" :class="fieldError" role="alert" data-test="name-error">
              {{ addErrors.name }}
            </p>
          </div>
          <Btn
            ref="addButton"
            type="submit"
            variant="primary"
            class="mt-5"
            :disabled="addBusy || !addKind"
            data-test="add-agent"
          >
            {{ texts.add }}
          </Btn>
        </div>
      </div>
    </form>

    <section>
      <div class="mb-2 flex items-center justify-end">
        <Btn size="sm" variant="quiet" @click="loadAgents()">{{ texts.refresh }}</Btn>
      </div>
      <div role="status">
        <p
          v-for="gone in removed"
          :key="gone.agentId"
          class="mb-2 text-[13px] break-words text-error"
          data-test="removed-agent"
        >
          {{ texts.signInAgentRemoved(gone.name) }}
        </p>
      </div>
      <div v-if="listFailed" class="flex flex-col items-start gap-2" data-test="list-failed">
        <p class="text-[13px] text-error">{{ texts.unreachable }}</p>
        <Btn size="sm" @click="loadAgents()">{{ texts.retry }}</Btn>
      </div>
      <p v-else-if="agents === null" class="text-[13px] text-muted" data-test="list-loading">
        {{ texts.loading }}
      </p>
      <p
        v-else-if="agents.length === 0"
        class="rounded-lg border border-dashed border-line-strong px-3.5 py-3 text-[13px] text-muted"
        data-test="empty"
      >
        {{ texts.noAgentsRegistered }}
      </p>
      <ul
        v-if="agents?.length"
        v-show="!listFailed"
        class="divide-y divide-line rounded-lg border border-line"
      >
        <li
          v-for="agent in agents"
          :key="agent.id"
          class="flex flex-col gap-2 px-3.5 py-2.5"
          data-test="agent"
        >
          <form
            v-if="renamingId === agent.id"
            class="flex flex-col gap-1"
            @submit.prevent="saveRename(agent)"
          >
            <div class="flex items-center gap-2">
              <input
                ref="renameInput"
                v-model="renameText"
                :aria-label="texts.fieldName"
                :class="[input, 'flex-1']"
                data-test="rename-input"
                @keydown.esc.stop.prevent="cancelRename"
              />
              <Btn type="submit" size="sm" variant="primary">{{ texts.save }}</Btn>
              <Btn size="sm" variant="quiet" @click="cancelRename">{{ texts.cancel }}</Btn>
            </div>
            <p v-if="renameError" :class="fieldError" role="alert" data-test="rename-error">
              {{ renameError }}
            </p>
          </form>
          <div v-else class="flex items-start gap-3 max-md:flex-wrap">
            <div class="min-w-0 flex-1 max-md:basis-full">
              <p class="flex min-w-0 items-center gap-1.5 text-[14px] font-medium">
                <AgentLogo :kind="agent.kind" />
                <span class="sr-only">{{ texts.columnName }}:</span>
                <span class="truncate" data-test="name">{{ agent.name }}</span>
                <span
                  v-if="defaultId === agent.id"
                  class="shrink-0 rounded-full border border-accent px-1.5 text-[11px] leading-4 font-normal text-accent"
                  data-test="default-badge"
                  >{{ texts.defaultAgent }}</span
                >
                <span class="sr-only">{{ texts.columnStatus }}:</span>
                <span
                  class="shrink-0 text-xs font-normal"
                  :class="statusColor(agent)"
                  data-test="status"
                  >{{ texts.status[agent.status] }}</span
                >
              </p>
              <p class="flex min-w-0 items-center gap-1 text-xs text-muted">
                <span class="sr-only">{{ texts.columnType }}:</span>
                <span class="shrink-0">{{ agent.kindName }}</span>
                <span aria-hidden="true">·</span>
                <span class="sr-only">{{ texts.configFolder }}:</span>
                <span
                  class="min-w-0 truncate font-mono"
                  :data-tip="agent.dirPath"
                  data-test="folder"
                  >{{ folderText(agent) }}</span
                >
              </p>
              <p
                v-if="agent.status !== 'ok' && agent.status !== 'not_signed_in' && agent.hint"
                class="mt-1 text-xs text-fg-2"
                data-test="hint"
              >
                {{ agent.hint }}
              </p>
            </div>
            <div
              v-if="removingId !== agent.id"
              class="flex shrink-0 gap-1 max-md:shrink max-md:flex-wrap"
            >
              <Btn
                v-if="!views.get(agent.id) || views.get(agent.id)?.state === 'succeeded'"
                :ref="(el) => keep(signInButtons, agent.id, el)"
                size="sm"
                :variant="agent.status === 'not_signed_in' ? 'default' : 'quiet'"
                :disabled="!canSignIn(agent)"
                data-test="sign-in"
                @click="signInTo(agent)"
              >
                {{ texts.signIn }}
              </Btn>
              <Btn size="sm" variant="quiet" data-test="toggle-default" @click="toggleDefault(agent)">
                {{ defaultId === agent.id ? texts.clearDefault : texts.setDefault }}
              </Btn>
              <Btn size="sm" variant="quiet" @click="startRename(agent)">{{ texts.rename }}</Btn>
              <Btn size="sm" variant="quiet" @click="askRemove(agent)">{{ texts.remove }}</Btn>
            </div>
          </div>
          <SignInSteps
            v-if="views.get(agent.id)"
            :ref="(el) => keep(steps, agent.id, el)"
            :machine="machine"
            :agent-id="agent.id"
            :view="views.get(agent.id)!"
          />
          <div
            v-if="removingId === agent.id"
            class="flex flex-col gap-2 rounded-lg border border-error-border bg-error-tint px-3 py-2.5"
          >
            <p class="text-[13px]" data-test="remove-text">{{ removeText(agent) }}</p>
            <WorkersChoice
              v-if="leadsWorkersOfOthers(agent)"
              v-model="removesWorkers"
              :question="texts.agentLeadsOthers"
              :keep="texts.keepWorkers"
              :remove="texts.removeWorkersToo"
              :disabled="removeBusy"
            />
            <TeamFailures
              v-if="notRemoved.length > 0"
              :failed="notRemoved"
              :say="texts.couldntRemove"
            />
            <p v-if="removeError" class="text-[13px] text-error" role="alert" data-test="remove-error">
              {{ removeError }}
            </p>
            <div class="flex justify-end gap-2">
              <Btn size="sm" variant="quiet" @click="removingId = null">{{ texts.cancel }}</Btn>
              <Btn
                size="sm"
                :disabled="removeBusy"
                data-test="confirm-remove"
                @click="confirmRemove(agent)"
              >
                {{ texts.remove }}
              </Btn>
            </div>
          </div>
        </li>
      </ul>
    </section>

    <AutoCompact :machine="machine" />
  </div>
  <!-- Never hidden with the rest: open but not shown, it would keep the whole page inert. -->
  <FolderPicker
    v-if="pickingFolder"
    :start="addFolder"
    :machine="machine"
    @close="pickingFolder = false"
    @pick="(p) => ((addFolder = p), (pickingFolder = false))"
  />
</template>
