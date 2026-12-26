<script setup lang="ts">
// Machines of Settings (PRD-33): the other machines the Hub manages, in the order they were added,
// each with how the core's connection to it is, why it is offline and what its user may want to
// fix. This machine's row, first, has only its version and updates: it cannot be renamed
// (PRD-33 acceptance 17), reconnected or removed. The list is machinesState, which the
// `machine.*` events keep current; what an action leads to (connected, renamed, removed) shows
// when its event comes.
//
// Each row also has its Hub's version and its updates (PRD-35): whether a newer version is there
// and the button for it, its last result, and what it waits for (update.ts has the rules).
//
// A name is renamed by clicking it (Enter or leaving the field saves, Escape cancels), as in the
// device list. A row opens one thing at a time below it: the question before removing, the
// password field, or the new host key to accept. Messages from the core are shown as it wrote
// them.
import { computed, nextTick, reactive, ref, watch } from 'vue'
import {
  acceptHostKey,
  ApiError,
  connectMachine,
  probeHostKey,
  redeployMachine,
  trustBuild,
  removeMachine,
  renameMachine,
  type HostKeyProbe,
  type MachineView,
} from '../../api'
import { stuckOn } from '../../files/edit/edits'
import { machineOf, machinesState } from '../../machines'
import { session } from '../../session'
import { checkUpdates } from '../../sessions'
import { texts } from '../../texts'
import { ui } from '../../ui'
import {
  batchText,
  canUpdate,
  canUpdateLocalFor,
  infoOf,
  localHasUpdate,
  localRunning,
  localUpdateBlocked,
  machineUpdating,
  remoteUpdateBlocked,
  resultText,
  updateAllBlocked,
  updateAllPlan,
  type UpdatePlan,
} from '../../update'
import Btn from '../ui/Btn.vue'
import AddMachine from './AddMachine.vue'
import MachineProgress from './MachineProgress.vue'
import UpdateQuestion from './UpdateQuestion.vue'

// Each time Machines is shown, not on mounting alone: Settings only hides it for another part.
watch(
  () => ui.section === 'machines',
  (isShown) => {
    if (isShown) void checkUpdates()
  },
  { immediate: true },
)

const machines = computed(() =>
  machinesState.order.map(machineOf).filter((m): m is MachineView => m !== null),
)

const reasonOf = (m: MachineView) => (m.reason === null ? undefined : texts.machineReason[m.reason])

/** What the last action on a machine came to, when it failed: the core's words. */
const errors = reactive<Record<string, string>>({})

/**
 * The core's message of a failed call; `null` when there is nothing to show here: signed out
 * meanwhile, or the core unreachable (which the whole app shows).
 */
function failure(e: unknown): string | null {
  if (!session.signedIn || !(e instanceof ApiError)) return null
  return e.message
}

function sayFailed(id: string, e: unknown) {
  const message = failure(e)
  if (message !== null) errors[id] = message
}

// What a row has open below it.
type Panel = { id: string; kind: 'remove' | 'password' | 'hostKey' | 'trust' }
const panel = ref<Panel | null>(null)
const isOpen = (id: string, kind: Panel['kind']) =>
  panel.value?.id === id && panel.value.kind === kind

function openPanel(id: string, kind: Panel['kind']) {
  renamingId.value = null
  asking.value = null
  delete errors[id]
  panel.value = { id, kind }
}

function closePanel() {
  panel.value = null
  password.value = ''
  passwordError.value = ''
  hostKey.value = null
}

// Renaming, one row at a time.
const renamingId = ref<string | null>(null)
const renameText = ref('')
const renameError = ref('')
const renameBusy = ref(false)
/** The text of the last attempt: leaving the field does not send it again. */
let tried = ''
const renameInput = ref<HTMLInputElement[]>([])

async function startRename(m: MachineView) {
  if (renameBusy.value) return
  closePanel()
  delete errors[m.id]
  renamingId.value = m.id
  renameText.value = m.name
  renameError.value = ''
  tried = m.name
  await nextTick()
  renameInput.value[0]?.select()
}

async function saveRename(m: MachineView, { onLeave = false } = {}) {
  if (renamingId.value !== m.id || renameBusy.value) return
  if (onLeave && renameText.value === tried) {
    if (!renameError.value) renamingId.value = null
    return
  }
  if (renameText.value === m.name) {
    renamingId.value = null
    return
  }
  tried = renameText.value
  renameBusy.value = true
  const stillEditing = () => renamingId.value === m.id
  try {
    const renamed = await renameMachine(m.id, renameText.value)
    if (stillEditing()) renamingId.value = null
    // Its `machine.renamed` event says the same; shown now rather than when it comes.
    machinesState.list = machinesState.list.map((x) =>
      x.id === renamed.id ? { ...x, name: renamed.name } : x,
    )
  } catch (e) {
    const message = failure(e)
    if (message === null) return
    // The core's words: a name must be 1 to 40 characters.
    if (stillEditing() && e instanceof ApiError && e.status === 400) {
      renameError.value = message
      return
    }
    if (stillEditing()) renamingId.value = null
    errors[m.id] = message
  } finally {
    renameBusy.value = false
  }
}

// Removing, after a question in the row.
const removeBusy = ref(false)

async function confirmRemove(m: MachineView) {
  if (removeBusy.value) return
  removeBusy.value = true
  try {
    await removeMachine(m.id)
    // The row goes with its `machine.removed` event.
    closePanel()
  } catch (e) {
    closePanel()
    sayFailed(m.id, e)
  } finally {
    removeBusy.value = false
  }
}

// Connecting again.
const reconnecting = reactive(new Set<string>())

async function reconnect(m: MachineView) {
  if (reconnecting.has(m.id)) return
  reconnecting.add(m.id)
  delete errors[m.id]
  void checkUpdates()
  try {
    await connectMachine(m.id)
  } catch (e) {
    sayFailed(m.id, e)
  } finally {
    reconnecting.delete(m.id)
  }
}

// The account's password, when this Hub's key no longer signs in.
// Kept in this field only, and emptied once sent.
const password = ref('')
const passwordError = ref('')
const passwordBusy = ref(false)
const passwordInput = ref<HTMLInputElement[]>([])

async function startPassword(m: MachineView) {
  openPanel(m.id, 'password')
  await nextTick()
  passwordInput.value[0]?.focus()
}

async function submitPassword(m: MachineView) {
  if (passwordBusy.value || password.value === '') return
  passwordBusy.value = true
  passwordError.value = ''
  const sent = password.value
  password.value = ''
  try {
    await connectMachine(m.id, sent)
    // Whether it worked comes as `machine.state`: `auth_failed` again shows the button again.
    if (isOpen(m.id, 'password')) closePanel()
  } catch (e) {
    const message = failure(e)
    if (message !== null && isOpen(m.id, 'password')) passwordError.value = message
  } finally {
    passwordBusy.value = false
  }
}

// A changed host key: read the new one, show it with a warning, accept it when asked.
const hostKey = ref<{ busy: boolean; probe: HostKeyProbe | null; error: string } | null>(null)

/** Counts the checks: an answer to one no longer shown is dropped. */
let hostKeyCheck = 0

async function checkHostKey(m: MachineView) {
  openPanel(m.id, 'hostKey')
  const mine = ++hostKeyCheck
  hostKey.value = { busy: true, probe: null, error: '' }
  const stillShown = () => mine === hostKeyCheck && isOpen(m.id, 'hostKey')
  try {
    const probe = await probeHostKey(m.id)
    if (stillShown()) hostKey.value = { busy: false, probe, error: '' }
  } catch (e) {
    if (stillShown()) hostKey.value = { busy: false, probe: null, error: failure(e) ?? '' }
  }
}

async function confirmHostKey(m: MachineView) {
  const current = hostKey.value
  if (!current?.probe || current.busy) return
  hostKey.value = { ...current, busy: true, error: '' }
  try {
    await acceptHostKey(m.id, current.probe.probe)
    if (isOpen(m.id, 'hostKey')) closePanel()
  } catch (e) {
    if (isOpen(m.id, 'hostKey')) hostKey.value = { ...current, busy: false, error: failure(e) ?? '' }
  }
}

// A program that is no official release: connect to that very one only when asked (PRD-59).
const trust = reactive({ busy: false, build: '', error: '' })

function askTrust(m: MachineView) {
  openPanel(m.id, 'trust')
  Object.assign(trust, { busy: false, build: m.heldBuild ?? '', error: '' })
}

async function confirmTrust(m: MachineView) {
  if (trust.busy) return
  trust.busy = true
  trust.error = ''
  try {
    await trustBuild(m.id, trust.build)
    if (isOpen(m.id, 'trust')) closePanel()
  } catch (e) {
    if (isOpen(m.id, 'trust')) trust.error = failure(e) ?? ''
  } finally {
    trust.busy = false
  }
}

// Installing the Hub again: the job's progress under the row until it is done.
const redeploys = reactive<Record<string, string>>({})

async function redeploy(m: MachineView) {
  if (redeploys[m.id] !== undefined) return
  delete errors[m.id]
  closePanel()
  try {
    const { job } = await redeployMachine(m.id)
    redeploys[m.id] = job
  } catch (e) {
    sayFailed(m.id, e)
  }
}

const redeployJob = (id: string) => {
  const job = redeploys[id]
  return job === undefined ? undefined : machinesState.jobs[job]
}

watch(
  () => Object.entries(redeploys).map(([id, job]) => [id, machinesState.jobs[job]] as const),
  (pairs) => {
    for (const [id, job] of pairs) {
      if (job?.status === 'done') delete redeploys[id]
      else if (job?.status === 'failed') {
        delete redeploys[id]
        if (job.error) errors[id] = job.error.message
      }
    }
  },
)

// Versions and updates (PRD-35). A version the core remembers from before a machine went offline
// may be out of date: shown only while connected (PRD decision 21).
const versionOf = (m: MachineView) =>
  m.state === 'connected' && m.remoteVersion !== null ? m.remoteVersion : texts.noVersion
const newVersionOf = (m: MachineView) =>
  m.state === 'connected' && infoOf(machinesState, m.id).hasUpdate && machinesState.latest !== null
    ? texts.newVersion(machinesState.latest)
    : null
const updating = (m: MachineView) => machineUpdating(machinesState, m.id)
const resultOf = (m: MachineView) =>
  resultText(machinesState, m, infoOf(machinesState, m.id).update)

const localVersion = computed(
  () => machinesState.local?.version ?? machinesState.localVersion ?? texts.noVersion,
)
const localNewVersion = computed(() =>
  localHasUpdate(machinesState) && machinesState.latest !== null
    ? texts.newVersion(machinesState.latest)
    : null,
)
const localCanUpdate = computed(
  () => localHasUpdate(machinesState) && !localRunning(machinesState),
)
const localResult = computed(() =>
  resultText(machinesState, null, machinesState.local?.update ?? null),
)
const localBlocked = computed(() => localUpdateBlocked(machinesState))
const remoteBlocked = computed(() => remoteUpdateBlocked(machinesState))

/** Why the update buttons `m`'s row shows are disabled; `null` when none is. */
function updateWaitOf(m: MachineView): string | null {
  if (canUpdate(machinesState, m) && remoteBlocked.value) return remoteBlocked.value
  if (canUpdateLocalFor(machinesState, m) && localBlocked.value) return localBlocked.value
  return null
}

const allPlan = computed(() => updateAllPlan(machinesState, machines.value))
const allBlocked = computed(() =>
  allPlan.value === null ? null : updateAllBlocked(machinesState, allPlan.value),
)
const batch = computed(() => batchText(machinesState, (id) => machineOf(id)?.name ?? id))

// The question before an update opens below what asked: a machine's row, this computer's
// (`local`) or the toolbar (`all`); the dialog is a modal already, so no modal on top of it.
// Focus goes back to the button once the question closes.
const asking = ref<{ key: string; plan: UpdatePlan; returnTo: HTMLElement | null } | null>(null)
const isAsking = (key: string) => asking.value?.key === key

function askUpdate(key: string, plan: UpdatePlan, e: Event) {
  renamingId.value = null
  closePanel()
  const returnTo = e.currentTarget instanceof HTMLElement ? e.currentTarget : null
  asking.value = { key, plan, returnTo }
}

async function closeAsking() {
  const returnTo = asking.value?.returnTo
  asking.value = null
  await nextTick()
  if (returnTo?.isConnected) returnTo.focus()
}

// Adding a machine takes the dialog's place of the list until it is done or cancelled.
const adding = ref(false)

function startAdding() {
  renamingId.value = null
  closePanel()
  asking.value = null
  adding.value = true
}

// Opened at a machine's fix (the sidebar's repair links) or at adding one: done at once. A
// redeploy starts without a further question, as its button here does; the link that opened the
// dialog was the question.
watch(
  () => ui.machinesOpts,
  async (opts) => {
    // Taken: shown again after a lock, it does not start the fix again.
    ui.machinesOpts = null
    if (opts?.action === 'add') {
      startAdding()
      return
    }
    const m = opts?.machine === undefined ? null : machineOf(opts.machine)
    if (!m) return
    adding.value = false
    await nextTick()
    const rowEl = [...document.querySelectorAll<HTMLElement>('[data-test=machine]')].find(
      (el) => el.dataset.id === m.id,
    )
    rowEl?.scrollIntoView?.({ block: 'nearest' })
    if (opts?.action === 'password') await startPassword(m)
    else if (opts?.action === 'redeploy') await redeploy(m)
    else if (opts?.action === 'accept_host_key') await checkHostKey(m)
    else if (opts?.action === 'trust_build') askTrust(m)
  },
  { immediate: true },
)

const questionBox = 'rounded-lg border border-line bg-sunken px-3 py-2.5'

const input =
  'h-8 w-full min-w-0 rounded-lg border border-line bg-bg px-2.5 text-[13px] text-fg focus:border-accent focus:outline-none'
</script>

<template>
  <div data-test="settings-machines">
    <div class="flex flex-col gap-3">
      <AddMachine v-if="adding" @cancel="adding = false" @done="adding = false" />
      <div
        v-if="!adding && (allPlan || batch)"
        class="flex flex-wrap items-center gap-x-2 gap-y-1"
        data-test="machines-toolbar"
      >
        <Btn
          v-if="allPlan"
          size="sm"
          :disabled="allBlocked !== null"
          data-test="machine-update-all"
          @click="askUpdate('all', allPlan, $event)"
        >
          {{ texts.updateAll }}
        </Btn>
        <span v-if="allPlan && allBlocked" class="text-xs text-muted" data-test="machine-update-all-wait">
          {{ allBlocked }}
        </span>
        <p v-if="batch" class="text-xs text-fg-2" data-test="machines-batch">
          <span>{{ batch.label }}</span>
          <span v-if="batch.detail" class="block whitespace-pre-line text-muted">{{ batch.detail }}</span>
        </p>
      </div>
      <UpdateQuestion
        v-if="!adding && isAsking('all') && asking"
        :class="questionBox"
        :plan="asking.plan"
        titled
        @cancel="closeAsking"
        @done="closeAsking"
      />
      <ul v-if="!adding" class="divide-y divide-line rounded-lg border border-line">
        <li class="flex flex-col gap-2 px-3.5 py-2.5" data-test="machine-local-row">
          <div class="min-w-0">
            <p class="truncate text-[14px] font-medium" data-test="machine-local-name">
              {{ texts.localMachine }}
            </p>
            <p class="flex flex-wrap items-center gap-x-1 text-xs text-muted">
              <span data-test="machine-local-version">{{ localVersion }}</span>
              <template v-if="localNewVersion">
                <span aria-hidden="true">·</span>
                <span class="text-accent" data-test="machine-local-new-version">{{ localNewVersion }}</span>
              </template>
            </p>
            <p v-if="localResult" class="text-xs text-fg-2" data-test="machine-local-result">
              <span>{{ localResult.label }}</span>
              <span v-if="localResult.detail" class="block whitespace-pre-line text-muted">{{
                localResult.detail
              }}</span>
            </p>
          </div>
          <div v-if="localCanUpdate" class="flex flex-wrap items-center gap-1.5">
            <Btn
              size="sm"
              :disabled="localBlocked !== null"
              data-test="machine-local-update"
              @click="askUpdate('local', { local: true, machines: [] }, $event)"
            >
              {{ texts.update }}
            </Btn>
            <span v-if="localBlocked" class="text-xs text-muted" data-test="machine-local-update-wait">
              {{ localBlocked }}
            </span>
          </div>
          <UpdateQuestion
            v-if="isAsking('local') && asking"
            :class="questionBox"
            :plan="asking.plan"
            titled
            @cancel="closeAsking"
            @done="closeAsking"
          />
        </li>
        <li
          v-for="m in machines"
          :key="m.id"
          class="flex flex-col gap-2 px-3.5 py-2.5"
          data-test="machine"
          :data-id="m.id"
        >
          <form
            v-if="renamingId === m.id"
            class="flex flex-col gap-1"
            @submit.prevent="saveRename(m)"
          >
            <input
              ref="renameInput"
              v-model="renameText"
              :aria-label="texts.fieldName"
              :class="input"
              data-test="machine-rename-input"
              @keydown.esc.stop.prevent="renamingId = null"
              @blur="saveRename(m, { onLeave: true })"
            />
            <p
              v-if="renameError"
              class="text-xs text-error"
              role="alert"
              data-test="machine-rename-error"
            >
              {{ renameError }}
            </p>
          </form>
          <div v-else class="min-w-0">
            <button
              type="button"
              class="max-w-full truncate rounded text-left text-[14px] font-medium hover:underline"
              :data-tip="texts.rename"
              data-test="machine-name"
              @click="startRename(m)"
            >
              {{ m.name }}
            </button>
            <p class="flex flex-wrap items-center gap-x-1 text-xs text-muted">
              <span data-test="machine-state">{{ texts.machineState[m.state] }}</span>
              <template v-if="m.state === 'offline' && reasonOf(m)">
                <span aria-hidden="true">·</span>
                <span data-test="machine-reason">{{ reasonOf(m) }}</span>
              </template>
              <span aria-hidden="true">·</span>
              <span data-test="machine-target">{{ m.target }}</span>
              <span aria-hidden="true">·</span>
              <span data-test="machine-os">{{ texts.machineOs[m.os] }}</span>
            </p>
            <p class="flex flex-wrap items-center gap-x-1 text-xs text-muted">
              <span data-test="machine-version">{{ versionOf(m) }}</span>
              <template v-if="newVersionOf(m)">
                <span aria-hidden="true">·</span>
                <span class="text-accent" data-test="machine-new-version">{{ newVersionOf(m) }}</span>
              </template>
              <template v-if="canUpdateLocalFor(machinesState, m)">
                <span aria-hidden="true">·</span>
                <span data-test="machine-remote-newer">{{ texts.remoteNewer }}</span>
              </template>
            </p>
            <!-- The core's words as plain text (they may name a log path), never as HTML. -->
            <p v-if="resultOf(m)" class="text-xs text-fg-2" data-test="machine-update-result">
              <span>{{ resultOf(m)!.label }}</span>
              <span v-if="resultOf(m)!.detail" class="block whitespace-pre-line text-muted">{{
                resultOf(m)!.detail
              }}</span>
            </p>
          </div>
          <p
            v-for="(text, i) in m.warnings.map(texts.machineWarning).filter((t) => t !== null)"
            :key="i"
            class="text-xs text-fg-2"
            data-test="machine-warning"
          >
            {{ text }}
          </p>
          <p v-if="errors[m.id]" class="text-xs text-error" role="alert" data-test="machine-error">
            {{ errors[m.id] }}
          </p>
          <div v-if="redeploys[m.id] !== undefined" data-test="machine-progress">
            <MachineProgress :job="redeployJob(m.id)" />
          </div>
          <div v-if="!isOpen(m.id, 'remove')" class="flex flex-wrap items-center gap-1.5">
            <Btn
              v-if="canUpdate(machinesState, m)"
              size="sm"
              :disabled="remoteBlocked !== null"
              data-test="machine-update"
              @click="askUpdate(m.id, { local: false, machines: [m.id] }, $event)"
            >
              {{ texts.update }}
            </Btn>
            <Btn
              v-if="canUpdateLocalFor(machinesState, m)"
              size="sm"
              :disabled="localBlocked !== null"
              data-test="machine-update-local"
              @click="askUpdate(m.id, { local: true, machines: [] }, $event)"
            >
              {{ texts.updateLocal }}
            </Btn>
            <!-- The core refuses these while the machine updates (409 UPDATE_RUNNING). -->
            <Btn
              size="sm"
              :disabled="m.state === 'connecting' || reconnecting.has(m.id) || updating(m)"
              :data-tip="updating(m) ? texts.machineUpdating : undefined"
              data-test="machine-reconnect"
              @click="reconnect(m)"
            >
              {{ texts.reconnect }}
            </Btn>
            <Btn
              v-if="m.actions.includes('password')"
              size="sm"
              data-test="machine-password"
              @click="startPassword(m)"
            >
              {{ texts.enterPassword }}
            </Btn>
            <Btn
              v-if="m.actions.includes('redeploy')"
              size="sm"
              :disabled="redeploys[m.id] !== undefined || updating(m)"
              :data-tip="updating(m) ? texts.machineUpdating : undefined"
              data-test="machine-redeploy"
              @click="redeploy(m)"
            >
              {{ texts.redeploy }}
            </Btn>
            <Btn
              v-if="m.actions.includes('accept_host_key')"
              size="sm"
              data-test="machine-check-host-key"
              @click="checkHostKey(m)"
            >
              {{ texts.checkHostKey }}
            </Btn>
            <Btn
              v-if="m.actions.includes('trust_build')"
              size="sm"
              data-test="machine-trust"
              @click="askTrust(m)"
            >
              {{ texts.trustBuild }}
            </Btn>
            <Btn
              size="sm"
              variant="quiet"
              :disabled="updating(m)"
              :data-tip="updating(m) ? texts.machineUpdating : undefined"
              data-test="machine-remove"
              @click="openPanel(m.id, 'remove')"
            >
              {{ texts.remove }}
            </Btn>
            <span v-if="updateWaitOf(m)" class="text-xs text-muted" data-test="machine-update-wait">
              {{ updateWaitOf(m) }}
            </span>
          </div>
          <UpdateQuestion
            v-if="isAsking(m.id) && asking"
            :class="questionBox"
            :plan="asking.plan"
            titled
            @cancel="closeAsking"
            @done="closeAsking"
          />
          <div
            v-if="isOpen(m.id, 'remove')"
            class="flex flex-col gap-2 rounded-lg border border-error-border bg-error-tint px-3 py-2.5"
          >
            <p class="text-[13px]" data-test="machine-remove-text">
              {{ texts.removeMachineConfirm(m.name) }}
            </p>
            <p v-if="stuckOn(m.id) > 0" class="text-[13px]" data-test="machine-remove-unsaved">
              {{ texts.removeMachineUnsaved(stuckOn(m.id)) }}
            </p>
            <div class="flex justify-end gap-2">
              <Btn size="sm" variant="quiet" data-test="machine-cancel-remove" @click="closePanel">
                {{ texts.cancel }}
              </Btn>
              <Btn
                size="sm"
                :disabled="removeBusy"
                data-test="machine-confirm-remove"
                @click="confirmRemove(m)"
              >
                {{ texts.remove }}
              </Btn>
            </div>
          </div>
          <form
            v-if="isOpen(m.id, 'password')"
            class="flex flex-col gap-1.5 rounded-lg border border-line bg-sunken px-3 py-2.5"
            data-test="machine-password-form"
            @submit.prevent="submitPassword(m)"
          >
            <label :for="`machine-password-${m.id}`" class="text-xs font-medium text-muted">
              {{ texts.enterPasswordFor(m.target) }}
            </label>
            <!-- Not saved by the browser: it is used once and the core does not keep it. -->
            <input
              :id="`machine-password-${m.id}`"
              ref="passwordInput"
              v-model="password"
              type="password"
              autocomplete="off"
              :class="input"
              data-test="machine-password-input"
              @keydown.esc.stop.prevent="closePanel"
            />
            <p class="text-xs text-muted">{{ texts.passwordUsedOnce }}</p>
            <p
              v-if="passwordError"
              class="text-xs text-error"
              role="alert"
              data-test="machine-password-error"
            >
              {{ passwordError }}
            </p>
            <div class="flex justify-end gap-2">
              <Btn size="sm" variant="quiet" @click="closePanel">{{ texts.cancel }}</Btn>
              <Btn
                type="submit"
                size="sm"
                variant="primary"
                :disabled="passwordBusy || password === ''"
                data-test="machine-password-submit"
              >
                {{ texts.reconnect }}
              </Btn>
            </div>
          </form>
          <div
            v-if="isOpen(m.id, 'hostKey') && hostKey"
            class="flex flex-col gap-2 rounded-lg border border-error-border bg-error-tint px-3 py-2.5"
            data-test="machine-host-key"
          >
            <p class="text-[13px]" data-test="machine-host-key-warning">
              {{ texts.hostKeyChangedWarning }}
            </p>
            <p v-if="hostKey.probe" class="font-mono text-xs break-all" data-test="machine-host-key-fingerprint">
              {{ hostKey.probe.keyType }} {{ hostKey.probe.fingerprint }}
            </p>
            <p v-else-if="hostKey.busy" class="text-xs text-muted">{{ texts.checkingMachine }}</p>
            <p
              v-if="hostKey.error"
              class="text-xs text-error"
              role="alert"
              data-test="machine-host-key-error"
            >
              {{ hostKey.error }}
            </p>
            <div class="flex justify-end gap-2">
              <Btn size="sm" variant="quiet" data-test="machine-host-key-cancel" @click="closePanel">
                {{ texts.cancel }}
              </Btn>
              <Btn
                size="sm"
                :disabled="hostKey.busy || !hostKey.probe"
                data-test="machine-host-key-accept"
                @click="confirmHostKey(m)"
              >
                {{ texts.acceptHostKey }}
              </Btn>
            </div>
          </div>
          <div
            v-if="isOpen(m.id, 'trust')"
            class="flex flex-col gap-2 rounded-lg border border-error-border bg-error-tint px-3 py-2.5"
            data-test="machine-trust-panel"
          >
            <p class="text-[13px]" data-test="machine-trust-warning">{{ texts.trustBuildWarning }}</p>
            <p v-if="trust.error" class="text-xs text-error" role="alert" data-test="machine-trust-error">
              {{ trust.error }}
            </p>
            <div class="flex justify-end gap-2">
              <Btn size="sm" variant="quiet" data-test="machine-trust-cancel" @click="closePanel">
                {{ texts.cancel }}
              </Btn>
              <Btn size="sm" :disabled="trust.busy" data-test="machine-trust-accept" @click="confirmTrust(m)">
                {{ texts.trustBuild }}
              </Btn>
            </div>
          </div>
        </li>
      </ul>
      <p v-if="!adding && machines.length === 0" class="text-[13px] text-muted" data-test="machines-empty">
        {{ texts.noMachines }}
      </p>
      <Btn v-if="!adding" class="self-start" data-test="machine-add" @click="startAdding">
        {{ texts.addMachine }}
      </Btn>
    </div>
  </div>
</template>
