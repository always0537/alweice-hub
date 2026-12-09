<script setup lang="ts">
// The agent page. Nothing here depends on which kind an agent is: names come from `kindName`,
// whether a folder can be picked from `customDir`, and how to fix a status from `hint`.
import { computed, nextTick, onMounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import {
  addAgent,
  ApiError,
  listAgents,
  listKinds,
  logout,
  removeAgent,
  renameAgent,
  scanAgents,
  type Agent,
  type AgentKind,
  type ScanResult,
} from '../api'
import ModalDialog from '../components/ModalDialog.vue'
import SelectMenu from '../components/SelectMenu.vue'
import { session } from '../session'
import { reloadSessions, removeSessions, sessionsState } from '../sessions'
import { texts } from '../texts'

const router = useRouter()

async function signOut() {
  try {
    await logout()
    session.signedIn = false
    session.signedOutNotice = false
    await router.replace('/login')
  } catch {
    // A 401 has already sent the app to /login, and "Can't reach" is already on screen.
  }
}

// Failures other than an ApiError (unreachable, 401) are already handled by the API layer.
const isApiError = (e: unknown): e is ApiError => e instanceof ApiError

// The list.
const agents = ref<Agent[] | null>(null)
const listFailed = ref(false)

async function loadAgents() {
  listFailed.value = false
  try {
    agents.value = await listAgents()
  } catch (e) {
    if (isApiError(e)) listFailed.value = true
  }
}

// Detected CLIs and candidate folders.
const scan = ref<ScanResult | null>(null)
const scanFailed = ref(false)
const scanning = ref(false)

async function runScan() {
  scanning.value = true
  scanFailed.value = false
  try {
    scan.value = await scanAgents()
  } catch (e) {
    if (isApiError(e)) scanFailed.value = true
  } finally {
    scanning.value = false
  }
}

const kinds = ref<AgentKind[]>([])

async function loadKinds() {
  try {
    kinds.value = await listKinds()
  } catch {
    // The add dialog then offers no type; the list shows what went wrong.
  }
}

onMounted(() => {
  loadAgents()
  loadKinds()
  runScan()
})

function folderText(agent: Agent) {
  return agent.isDefaultDir ? agent.dirPath + texts.defaultSuffix : agent.dirPath
}

// Adding.
const adding = ref(false)
const addKind = ref('')
const addFolder = ref('')
const addName = ref('')
const addBusy = ref(false)
const addErrors = ref({ kind: '', folder: '', name: '' })

const kindOptions = computed(() => kinds.value.map((k) => ({ value: k.kind, label: k.kindName })))
const chosenKind = computed(() => kinds.value.find((k) => k.kind === addKind.value))
const suggestions = computed(() =>
  (scan.value?.candidates ?? []).filter((c) => c.kind === addKind.value),
)

function openAdd() {
  addKind.value = kinds.value[0]?.kind ?? ''
  addFolder.value = ''
  addName.value = ''
  addErrors.value = { kind: '', folder: '', name: '' }
  adding.value = true
}

/** Shows the core's message next to the field it is about. */
function placeAddError(e: ApiError) {
  const errors = { kind: '', folder: '', name: '' }
  if (e.code === 'INVALID_NAME' || e.code === 'DUPLICATE_NAME') errors.name = e.message
  else if ((e.code.startsWith('DIR_') || e.code === 'DUPLICATE_DIR') && chosenKind.value?.customDir)
    errors.folder = e.message
  else errors.kind = e.message
  addErrors.value = errors
}

async function submitAdd() {
  if (addBusy.value) return
  addBusy.value = true
  const folder = chosenKind.value?.customDir ? addFolder.value.trim() : ''
  try {
    await addAgent(addKind.value, folder === '' ? null : folder, addName.value)
    adding.value = false
    // The sidebar too: "Register an agent first." no longer applies.
    await Promise.all([loadAgents(), reloadSessions()])
  } catch (e) {
    if (isApiError(e)) placeAddError(e)
  } finally {
    addBusy.value = false
  }
}

// Renaming, in the row.
const renamingId = ref<string | null>(null)
const renameText = ref('')
const renameError = ref('')
const renameInput = ref<HTMLInputElement[]>([])

async function startRename(agent: Agent) {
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
    await renameAgent(agent.id, renameText.value)
    renamingId.value = null
    await loadAgents()
  } catch (e) {
    if (!isApiError(e)) return
    if (e.code === 'NOT_FOUND') {
      // Removed elsewhere (the CLI, another tab): show the list as it is now.
      renamingId.value = null
      await loadAgents()
    } else {
      renameError.value = e.message
    }
  }
}

// Removing, after asking.
const removing = ref<Agent | null>(null)
const removeError = ref('')

/** The sessions on the list that go with the agent. */
function sessionIdsOf(agent: Agent): string[] {
  return (sessionsState.sessions ?? []).filter((s) => s.agentId === agent.id).map((s) => s.id)
}

/**
 * The question before removing; it says how many sessions go too, when any do, and how many of
 * them run and will be ended.
 */
function removeText(agent: Agent): string {
  const parts = [texts.removeConfirm(agent.name, agent.dirPath)]
  const ids = new Set(sessionIdsOf(agent))
  if (ids.size > 0) parts.push(texts.removeAgentSessions(ids.size))
  const running = (sessionsState.sessions ?? []).filter(
    (s) => ids.has(s.id) && s.state !== 'ended',
  ).length
  if (running > 0) parts.push(texts.removeAgentRunning(running))
  return parts.join(' ')
}

function askRemove(agent: Agent) {
  removeError.value = ''
  removing.value = agent
}

const addButton = ref<HTMLButtonElement>()

/** Closes the dialog, takes the agent's sessions off the sidebar (with their tabs) and lists
 * again; focus goes to Add agent, since the row it came from is gone. */
async function afterRemove(agent: Agent) {
  removing.value = null
  removeSessions(sessionIdsOf(agent))
  await Promise.all([loadAgents(), reloadSessions()])
  await nextTick()
  addButton.value?.focus()
}

async function confirmRemove() {
  const agent = removing.value
  if (!agent) return
  try {
    await removeAgent(agent.id)
    await afterRemove(agent)
  } catch (e) {
    if (!isApiError(e)) return
    if (e.code === 'NOT_FOUND') {
      // Already gone, and its sessions with it: nothing left to remove.
      await afterRemove(agent)
    } else {
      removeError.value = e.message
    }
  }
}

const button = 'rounded border border-slate-300 px-3 py-1.5 hover:bg-slate-100'
const smallButton = 'rounded border border-slate-300 px-2 py-1 text-sm hover:bg-slate-100'
const primary = 'rounded bg-slate-900 px-4 py-2 text-white disabled:opacity-60'
</script>

<template>
  <section class="flex flex-col gap-8">
    <div class="flex items-center justify-between">
      <h1 class="text-2xl font-semibold">{{ texts.agentsTitle }}</h1>
      <button type="button" :class="button" @click="signOut">{{ texts.signOut }}</button>
    </div>

    <section data-test="scan" class="rounded border border-slate-200 p-4">
      <div class="flex items-center justify-between">
        <h2 class="font-semibold">{{ texts.detectedClis }}</h2>
        <button type="button" :class="smallButton" :disabled="scanning" @click="runScan">
          {{ texts.scanAgain }}
        </button>
      </div>
      <p v-if="scanning && !scan" class="mt-2" data-test="scan-loading">{{ texts.loading }}</p>
      <p v-else-if="scanFailed" class="mt-2" data-test="scan-failed">{{ texts.unreachable }}</p>
      <p v-else-if="scan && scan.clis.length === 0" class="mt-2" data-test="no-cli">
        {{ texts.noCliFound }}
      </p>
      <ul v-else-if="scan" class="mt-2 flex flex-col gap-1 text-sm">
        <li v-for="cli in scan.clis" :key="cli.kind" data-test="cli">
          <span class="font-medium">{{ cli.kindName }}</span>
          <span class="mx-2 break-all text-slate-600">{{ cli.path }}</span>
          <span>{{ cli.version ?? texts.unknownVersion }}</span>
        </li>
      </ul>
    </section>

    <section class="flex flex-col gap-3">
      <div class="flex gap-2">
        <button type="button" :class="button" @click="loadAgents">{{ texts.refresh }}</button>
        <button
          ref="addButton"
          type="button"
          :class="button"
          data-test="add-agent"
          @click="openAdd"
        >
          {{ texts.addAgent }}
        </button>
      </div>

      <div v-if="listFailed" data-test="list-failed">
        <p>{{ texts.unreachable }}</p>
        <button type="button" :class="[button, 'mt-2']" @click="loadAgents">
          {{ texts.retry }}
        </button>
      </div>
      <p v-else-if="agents === null" data-test="list-loading">{{ texts.loading }}</p>
      <div v-else-if="agents.length === 0" data-test="empty">
        <p>{{ texts.noAgents }}</p>
        <button type="button" :class="[button, 'mt-2']" @click="openAdd">
          {{ texts.addAgent }}
        </button>
      </div>
      <table v-else class="w-full text-left text-sm">
        <thead>
          <tr class="border-b border-slate-200">
            <th class="py-2 pr-3">{{ texts.columnName }}</th>
            <th class="py-2 pr-3">{{ texts.columnType }}</th>
            <th class="py-2 pr-3">{{ texts.columnFolder }}</th>
            <th class="py-2 pr-3">{{ texts.columnStatus }}</th>
            <th class="py-2"></th>
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="agent in agents"
            :key="agent.id"
            class="border-b border-slate-100 align-top"
            data-test="agent"
          >
            <td class="py-2 pr-3">
              <form
                v-if="renamingId === agent.id"
                class="flex flex-col gap-1"
                @submit.prevent="saveRename(agent)"
                @keydown.esc="cancelRename"
              >
                <input
                  ref="renameInput"
                  v-model="renameText"
                  :aria-label="texts.fieldName"
                  class="rounded border border-slate-300 px-2 py-1"
                  data-test="rename-input"
                />
                <div class="flex gap-1">
                  <button type="submit" :class="smallButton">{{ texts.save }}</button>
                  <button type="button" :class="smallButton" @click="cancelRename">
                    {{ texts.cancel }}
                  </button>
                </div>
                <p v-if="renameError" class="text-red-700" role="alert" data-test="rename-error">
                  {{ renameError }}
                </p>
              </form>
              <span v-else data-test="name">{{ agent.name }}</span>
            </td>
            <td class="py-2 pr-3">{{ agent.kindName }}</td>
            <td class="py-2 pr-3 break-all" data-test="folder">{{ folderText(agent) }}</td>
            <td class="py-2 pr-3">
              <span data-test="status">{{ texts.status[agent.status] }}</span>
              <p
                v-if="agent.status !== 'ok' && agent.hint"
                class="text-slate-600"
                data-test="hint"
              >
                {{ agent.hint }}
              </p>
            </td>
            <td class="py-2 whitespace-nowrap">
              <button
                v-if="renamingId !== agent.id"
                type="button"
                :class="[smallButton, 'mr-1']"
                @click="startRename(agent)"
              >
                {{ texts.rename }}
              </button>
              <button type="button" :class="smallButton" @click="askRemove(agent)">
                {{ texts.remove }}
              </button>
            </td>
          </tr>
        </tbody>
      </table>
    </section>

    <ModalDialog v-if="adding" labelledby="add-title" @close="adding = false">
      <form class="flex flex-col gap-3" data-test="add-form" @submit.prevent="submitAdd">
        <h2 id="add-title" class="text-lg font-semibold">{{ texts.addAgent }}</h2>
        <div class="flex flex-col gap-1">
          <span id="add-type-label" class="font-medium">{{ texts.fieldType }}</span>
          <SelectMenu
            id="add-type"
            v-model="addKind"
            :options="kindOptions"
            labelledby="add-type-label"
          />
          <p v-if="addErrors.kind" class="text-red-700" role="alert" data-test="kind-error">
            {{ addErrors.kind }}
          </p>
        </div>
        <div v-if="chosenKind?.customDir" class="flex flex-col gap-1">
          <label for="add-folder" class="font-medium">{{ texts.fieldFolder }}</label>
          <input
            id="add-folder"
            v-model="addFolder"
            :placeholder="texts.folderPlaceholder"
            class="rounded border border-slate-300 px-3 py-2"
          />
          <div v-if="suggestions.length" class="flex flex-wrap items-center gap-1 text-sm">
            <span class="text-slate-600">{{ texts.suggestions }}:</span>
            <button
              v-for="c in suggestions"
              :key="c.label"
              type="button"
              :class="smallButton"
              data-test="suggestion"
              @click="addFolder = c.dir ?? ''"
            >
              {{ c.label }}
            </button>
          </div>
          <p v-if="addErrors.folder" class="text-red-700" role="alert" data-test="folder-error">
            {{ addErrors.folder }}
          </p>
        </div>
        <div class="flex flex-col gap-1">
          <label for="add-name" class="font-medium">{{ texts.fieldName }}</label>
          <input
            id="add-name"
            v-model="addName"
            class="rounded border border-slate-300 px-3 py-2"
          />
          <p v-if="addErrors.name" class="text-red-700" role="alert" data-test="name-error">
            {{ addErrors.name }}
          </p>
        </div>
        <div class="flex justify-end gap-2">
          <button type="button" :class="button" @click="adding = false">
            {{ texts.cancel }}
          </button>
          <button type="submit" :class="primary" :disabled="!addKind">
            {{ texts.add }}
          </button>
        </div>
      </form>
    </ModalDialog>

    <ModalDialog v-if="removing" labelledby="remove-text" @close="removing = null">
      <p id="remove-text" data-test="remove-text">
        {{ removeText(removing) }}
      </p>
      <p v-if="removeError" class="mt-2 text-red-700" role="alert">{{ removeError }}</p>
      <div class="mt-4 flex justify-end gap-2">
        <button type="button" :class="button" @click="removing = null">
          {{ texts.cancel }}
        </button>
        <button type="button" :class="primary" data-test="confirm-remove" @click="confirmRemove">
          {{ texts.remove }}
        </button>
      </div>
    </ModalDialog>
  </section>
</template>
