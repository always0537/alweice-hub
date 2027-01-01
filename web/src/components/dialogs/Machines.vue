<script setup lang="ts">
import { computed, nextTick, reactive, ref, watch } from 'vue'
import {
  acceptHostKey,
  ApiError,
  connectMachine,
  getConnectScript,
  probeHostKey,
  redeployMachine,
  trustBuild,
  removeMachine,
  renameMachine,
  setConnectScript,
  type HostKeyProbe,
  type MachineId,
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
  canUpdateLocal,
  canUpdateLocalFor,
  infoOf,
  isNewerThanLocal,
  localHasUpdate,
  localUpdateBlocked,
  machineInstalling,
  remoteUpdateBlocked,
  resultText,
  updateAllBlocked,
  updateAllPlan,
  updateOf,
  waitOf,
  type UpdatePlan,
} from '../../update'
import Btn from '../ui/Btn.vue'
import AddMachine from './AddMachine.vue'
import MachineProgress from './MachineProgress.vue'
import UpdateQuestion from './UpdateQuestion.vue'
import UpdateWaiting from './UpdateWaiting.vue'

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

const errors = reactive<Record<string, string>>({})

function failure(e: unknown): string | null {
  if (!session.signedIn || !(e instanceof ApiError)) return null
  return e.message
}

function sayFailed(id: string, e: unknown) {
  const message = failure(e)
  if (message !== null) errors[id] = message
}

type Panel = { id: string; kind: 'remove' | 'password' | 'hostKey' | 'trust' | 'script' }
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

const renamingId = ref<string | null>(null)
const renameText = ref('')
const renameError = ref('')
const renameBusy = ref(false)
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
    machinesState.list = machinesState.list.map((x) =>
      x.id === renamed.id ? { ...x, name: renamed.name } : x,
    )
  } catch (e) {
    const message = failure(e)
    if (message === null) return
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

const removeBusy = ref(false)

async function confirmRemove(m: MachineView) {
  if (removeBusy.value) return
  removeBusy.value = true
  try {
    await removeMachine(m.id)
    closePanel()
  } catch (e) {
    closePanel()
    sayFailed(m.id, e)
  } finally {
    removeBusy.value = false
  }
}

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

// The password is kept in this field only, and emptied once sent.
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
    if (isOpen(m.id, 'password')) closePanel()
  } catch (e) {
    const message = failure(e)
    if (message !== null && isOpen(m.id, 'password')) passwordError.value = message
  } finally {
    passwordBusy.value = false
  }
}

const script = reactive({ isLoaded: false, isSaving: false, text: '', error: '' })
const scriptInput = ref<HTMLInputElement[]>([])
const scriptExample = computed(
  () => texts.connectionScriptExample[machinesState.localOs ?? 'windows'],
)

let scriptOpening = 0

async function startScript(m: MachineView) {
  openPanel(m.id, 'script')
  const mine = ++scriptOpening
  const stillShown = () => mine === scriptOpening && isOpen(m.id, 'script')
  Object.assign(script, { isLoaded: false, isSaving: false, text: '', error: '' })
  try {
    const kept = await getConnectScript(m.id)
    if (!stillShown()) return
    script.text = kept.script ?? ''
    script.isLoaded = true
    await nextTick()
    scriptInput.value[0]?.focus()
  } catch (e) {
    if (stillShown()) script.error = failure(e) ?? ''
  }
}

async function saveScript(m: MachineView) {
  if (!script.isLoaded || script.isSaving) return
  const mine = scriptOpening
  const stillShown = () => mine === scriptOpening && isOpen(m.id, 'script')
  script.isSaving = true
  script.error = ''
  try {
    await setConnectScript(m.id, script.text)
    if (stillShown()) closePanel()
  } catch (e) {
    if (stillShown()) script.error = failure(e) ?? ''
  } finally {
    if (stillShown()) script.isSaving = false
  }
}

const scriptErrors = reactive<Record<string, string>>({})
const failedScripts = computed(() =>
  ui.section === 'machines'
    ? machines.value.filter((m) => m.script === 'failed').map((m) => m.id)
    : [],
)

async function readScriptError(id: string) {
  delete scriptErrors[id]
  try {
    const { error } = await getConnectScript(id)
    if (error !== null) scriptErrors[id] = error
  } catch {
    return
  }
}

watch(
  failedScripts,
  (now, before = []) => {
    for (const id of now) if (!before.includes(id)) void readScriptError(id)
  },
  { immediate: true },
)

const stateTextOf = (m: MachineView) =>
  m.script === 'running' ? texts.connectionScriptRunning : texts.machineState[m.state]

const hostKey = ref<{ busy: boolean; probe: HostKeyProbe | null; error: string } | null>(null)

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

const versionOf = (m: MachineView) =>
  m.state === 'connected' && m.remoteVersion !== null ? m.remoteVersion : texts.noVersion
const newVersionOf = (m: MachineView) =>
  m.state === 'connected' && infoOf(machinesState, m.id).hasUpdate && machinesState.latest !== null
    ? texts.newVersion(machinesState.latest)
    : null
const updating = (m: MachineView) => machineInstalling(machinesState, m.id)
const resultOf = (m: MachineView) => resultText(machinesState, m, updateOf(machinesState, m.id))

const localVersion = computed(
  () => machinesState.local?.version ?? machinesState.localVersion ?? texts.noVersion,
)
const localNewVersion = computed(() =>
  localHasUpdate(machinesState) && machinesState.latest !== null
    ? texts.newVersion(machinesState.latest)
    : null,
)
const localCanUpdate = computed(() => canUpdateLocal(machinesState))
const localResult = computed(() =>
  resultText(machinesState, null, updateOf(machinesState, 'local')),
)
const localWait = computed(() => waitOf(machinesState, 'local'))
const localBlocked = computed(() => localUpdateBlocked(machinesState))
const remoteBlocked = computed(() => remoteUpdateBlocked(machinesState))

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

const adding = ref(false)

function startAdding() {
  renamingId.value = null
  closePanel()
  asking.value = null
  adding.value = true
}

const rowOf = (id: MachineId) =>
  [
    ...document.querySelectorAll<HTMLElement>('[data-test=machine-local-row], [data-test=machine]'),
  ].find((el) => el.dataset.id === id)

watch(
  () => ui.machinesOpts,
  async (opts) => {
    ui.machinesOpts = null
    if (opts?.action === 'add') {
      startAdding()
      return
    }
    if (opts?.machine === undefined) return
    const m = machineOf(opts.machine)
    if (!m && opts.machine !== 'local') return
    adding.value = false
    await nextTick()
    rowOf(opts.machine)?.scrollIntoView?.({ block: 'nearest' })
    if (!m) return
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
        <li class="flex flex-col gap-2 px-3.5 py-2.5" data-test="machine-local-row" data-id="local">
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
          <UpdateWaiting v-if="localWait" machine="local" :wait="localWait" />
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
              <span data-test="machine-state">{{ stateTextOf(m) }}</span>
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
              <template v-if="isNewerThanLocal(machinesState, m)">
                <span aria-hidden="true">·</span>
                <span data-test="machine-remote-newer">{{ texts.remoteNewer }}</span>
              </template>
            </p>
            <p v-if="resultOf(m)" class="text-xs text-fg-2" data-test="machine-update-result">
              <span>{{ resultOf(m)!.label }}</span>
              <span v-if="resultOf(m)!.detail" class="block whitespace-pre-line text-muted">{{
                resultOf(m)!.detail
              }}</span>
            </p>
          </div>
          <UpdateWaiting
            v-if="waitOf(machinesState, m.id)"
            :machine="m.id"
            :wait="waitOf(machinesState, m.id)!"
          />
          <p
            v-for="(text, i) in m.warnings.map(texts.machineWarning).filter((t) => t !== null)"
            :key="i"
            class="text-xs text-fg-2"
            data-test="machine-warning"
          >
            {{ text }}
          </p>
          <p
            v-if="m.script === 'failed'"
            class="text-xs break-words text-error"
            data-test="machine-script-failed"
          >
            {{ texts.connectionScriptFailed(scriptErrors[m.id]) }}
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
            <Btn size="sm" variant="quiet" data-test="machine-script" @click="startScript(m)">
              {{ texts.connectionScript }}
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
          <form
            v-if="isOpen(m.id, 'script')"
            class="flex flex-col gap-1.5 rounded-lg border border-line bg-sunken px-3 py-2.5"
            data-test="machine-script-form"
            @submit.prevent="saveScript(m)"
          >
            <label :for="`machine-script-${m.id}`" class="text-xs font-medium text-muted">
              {{ texts.connectionScript }}
            </label>
            <input
              :id="`machine-script-${m.id}`"
              ref="scriptInput"
              v-model="script.text"
              type="text"
              spellcheck="false"
              autocapitalize="off"
              autocomplete="off"
              :placeholder="scriptExample"
              :disabled="!script.isLoaded"
              :class="[input, 'font-mono']"
              data-test="machine-script-input"
              @keydown.esc.stop.prevent="closePanel"
            />
            <p class="text-xs text-muted" data-test="machine-script-help">
              {{ texts.connectionScriptHelp }}
            </p>
            <p
              v-if="script.error"
              class="text-xs break-words text-error"
              role="alert"
              data-test="machine-script-error"
            >
              {{ script.error }}
            </p>
            <div class="flex justify-end gap-2">
              <Btn size="sm" variant="quiet" data-test="machine-script-cancel" @click="closePanel">
                {{ texts.cancel }}
              </Btn>
              <Btn
                type="submit"
                size="sm"
                variant="primary"
                :disabled="!script.isLoaded || script.isSaving"
                data-test="machine-script-save"
              >
                {{ texts.save }}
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
