<script setup lang="ts">
// The machines dialog (PRD-33): the other machines the Hub manages, in the order they were added,
// each with how the core's connection to it is, why it is offline and what its user may want to
// fix. This machine is not on it: its name cannot be changed (PRD-33 acceptance 17). The list is
// machinesState, which the `machine.*` events keep current; what an action leads to (connected,
// renamed, removed) shows when its event comes.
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
  removeMachine,
  renameMachine,
  type HostKeyProbe,
  type MachineView,
} from '../../api'
import { machineOf, machinesState } from '../../machines'
import { session } from '../../session'
import { texts } from '../../texts'
import { ui } from '../../ui'
import Btn from '../ui/Btn.vue'
import Modal from '../ui/Modal.vue'
import AddMachine from './AddMachine.vue'
import MachineProgress from './MachineProgress.vue'

const emit = defineEmits<{ close: [] }>()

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
type Panel = { id: string; kind: 'remove' | 'password' | 'hostKey' }
const panel = ref<Panel | null>(null)
const isOpen = (id: string, kind: Panel['kind']) =>
  panel.value?.id === id && panel.value.kind === kind

function openPanel(id: string, kind: Panel['kind']) {
  renamingId.value = null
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

// Adding a machine takes the dialog's place of the list until it is done or cancelled.
const adding = ref(false)

function startAdding() {
  renamingId.value = null
  closePanel()
  adding.value = true
}

// Opened at a machine's fix (the sidebar's repair links) or at adding one: done at once. A
// redeploy starts without a further question, as its button here does; the link that opened the
// dialog was the question.
watch(
  () => ui.machinesOpts,
  async (opts) => {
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
  },
  { immediate: true },
)

const input =
  'h-8 w-full min-w-0 rounded-lg border border-line bg-bg px-2.5 text-[13px] text-fg focus:border-accent focus:outline-none'
</script>

<template>
  <Modal :title="texts.machines" @close="emit('close')">
    <div class="flex flex-col gap-3">
      <AddMachine v-if="adding" @cancel="adding = false" @done="adding = false" />
      <p v-else-if="machines.length === 0" class="text-[13px] text-muted" data-test="machines-empty">
        {{ texts.noMachines }}
      </p>
      <ul v-else class="divide-y divide-line rounded-lg border border-line">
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
          </div>
          <p
            v-for="(w, i) in m.warnings"
            :key="i"
            class="text-xs text-fg-2"
            data-test="machine-warning"
          >
            {{ texts.machineWarning(w) }}
          </p>
          <p v-if="errors[m.id]" class="text-xs text-error" role="alert" data-test="machine-error">
            {{ errors[m.id] }}
          </p>
          <div v-if="redeploys[m.id] !== undefined" data-test="machine-progress">
            <MachineProgress :job="redeployJob(m.id)" />
          </div>
          <div v-if="!isOpen(m.id, 'remove')" class="flex flex-wrap gap-1.5">
            <Btn
              size="sm"
              :disabled="m.state === 'connecting' || reconnecting.has(m.id)"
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
              :disabled="redeploys[m.id] !== undefined"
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
              size="sm"
              variant="quiet"
              data-test="machine-remove"
              @click="openPanel(m.id, 'remove')"
            >
              {{ texts.remove }}
            </Btn>
          </div>
          <div
            v-if="isOpen(m.id, 'remove')"
            class="flex flex-col gap-2 rounded-lg border border-error-border bg-error-tint px-3 py-2.5"
          >
            <p class="text-[13px]" data-test="machine-remove-text">
              {{ texts.removeMachineConfirm(m.name) }}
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
        </li>
      </ul>
      <Btn v-if="!adding" class="self-start" data-test="machine-add" @click="startAdding">
        {{ texts.addMachine }}
      </Btn>
    </div>
  </Modal>
</template>
