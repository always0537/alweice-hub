<script setup lang="ts">
// Adding a machine (PRD-33 acceptance 1): an SSH target (a Host of `~/.ssh/config`, offered as
// suggestions, or `user@host[:port]`), then the host key the core read there, which the user
// checks before anything is trusted (ADR-33-3), with the name to give it. Then the job's steps as
// its `machine.add` events tell them; the account's password once, when no key of this computer
// signs in there (acceptance 2); and in the end the machine on the list, or why it failed with a
// way back to try again (acceptance 3). Messages from the core are shown as they were written.
//
// Leaving while the job runs, by Cancel or by closing the dialog, cancels it (acceptance 3): the
// core undoes what it did and the job ends `failed` `CANCELLED`. Once it is over (done, failed,
// or waiting for the password), leaving sends nothing.
import { nextTick, onBeforeUnmount, onMounted, ref, useId, watch } from 'vue'
import {
  addMachine,
  ApiError,
  cancelAddJob,
  listMachines,
  probeTarget,
  type TargetProbe,
} from '../../api'
import { machinesState, type MachineJob } from '../../machines'
import { session } from '../../session'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import MachineProgress from './MachineProgress.vue'

const emit = defineEmits<{ cancel: []; done: [] }>()

type Step = 'target' | 'confirm' | 'progress' | 'password' | 'failed'
const step = ref<Step>('target')
const target = ref('')
const configHosts = ref<string[]>([])
const probe = ref<TargetProbe | null>(null)
const name = ref('')
/** Whether the user typed the name: a new check then leaves it as it is. */
let nameTyped = false
const typedName = () => (nameTyped = true)
const job = ref<string | null>(null)
const busy = ref(false)
const error = ref('')

const hostsId = useId()
const targetInput = ref<HTMLInputElement | null>(null)

onMounted(() => {
  targetInput.value?.focus()
  listMachines().then(
    (r) => (configHosts.value = r.configHosts),
    // Only the suggestions are missing; the target can still be typed.
    () => {},
  )
})

/** The core's message; `null` when signed out meanwhile or the core is unreachable (shown elsewhere). */
function failure(e: unknown): string | null {
  if (!session.signedIn || !(e instanceof ApiError)) return null
  return e.message
}

async function check() {
  const t = target.value.trim()
  if (busy.value || t === '') return
  busy.value = true
  error.value = ''
  try {
    const found = await probeTarget(t)
    probe.value = found
    if (!nameTyped) name.value = found.suggestedName
    step.value = 'confirm'
  } catch (e) {
    error.value = failure(e) ?? ''
  } finally {
    busy.value = false
  }
}

/**
 * Back to the target, keeping it and the name: the host key was not the expected one, the user
 * tries again after a failure, or the check expired.
 */
async function backToTarget() {
  step.value = 'target'
  probe.value = null
  job.value = null
  error.value = ''
  failed.value = null
  await nextTick()
  targetInput.value?.focus()
}

/** Starts the job; `password` when the last one asked for it. */
async function add(password?: string) {
  if (busy.value || !probe.value) return
  busy.value = true
  error.value = ''
  try {
    job.value = (await addMachine(probe.value.probe, name.value, password)).job
    cancelling.value = false
    step.value = 'progress'
  } catch (e) {
    const message = failure(e) ?? ''
    // The check is over (it lasts 10 minutes): the target has to be checked again.
    if (e instanceof ApiError && e.code === 'PROBE_EXPIRED') await backToTarget()
    error.value = message
  } finally {
    busy.value = false
  }
}

// The job: its latest event, kept by machinesState.
const jobState = (): MachineJob | undefined =>
  job.value === null ? undefined : machinesState.jobs[job.value]
/** What the job came to when it failed. */
const failed = ref<MachineJob['error'] | null>(null)

watch(jobState, async (j) => {
  if (step.value !== 'progress' || !j) return
  if (j.status === 'done') emit('done')
  else if (j.status === 'failed') {
    failed.value = j.error ?? null
    step.value = 'failed'
  } else if (j.status === 'needs_password') {
    step.value = 'password'
    await nextTick()
    passwordInput.value?.focus()
  }
})

/** Whether the job is still under way: sent, and no event yet says it is over. */
const running = () =>
  step.value === 'progress' && job.value !== null && (jobState()?.status ?? 'running') === 'running'

const cancelling = ref(false)

function cancel() {
  if (!running() || cancelling.value) return
  cancelling.value = true
  // Not waited for: the job's `failed` `CANCELLED` says it stopped. A job already over answers
  // 404, and its own last event says how it ended.
  cancelAddJob(job.value!).catch(() => {})
}

// Closing the dialog is Cancel. Not when signed out meanwhile: the core would answer 401.
onBeforeUnmount(() => {
  if (session.signedIn) cancel()
})

// The account's password, kept in this field only and emptied once sent.
const password = ref('')
const passwordInput = ref<HTMLInputElement | null>(null)

async function submitPassword() {
  if (password.value === '') return
  const sent = password.value
  password.value = ''
  await add(sent)
}

const who = (p: TargetProbe) => `${p.resolved.user}@${p.resolved.host}:${p.resolved.port}`

const input =
  'h-8 w-full min-w-0 rounded-lg border border-line bg-bg px-2.5 text-[13px] text-fg focus:border-accent focus:outline-none'
</script>

<template>
  <div class="flex flex-col gap-3" data-test="add-machine">
    <form v-if="step === 'target'" class="flex flex-col gap-1.5" @submit.prevent="check">
      <label for="add-machine-target" class="text-xs font-medium text-muted">
        {{ texts.machineTargetLabel }}
      </label>
      <input
        id="add-machine-target"
        ref="targetInput"
        v-model="target"
        :list="hostsId"
        autocomplete="off"
        spellcheck="false"
        :class="input"
        :disabled="busy"
        data-test="add-machine-target"
      />
      <datalist :id="hostsId" data-test="add-machine-hosts">
        <option v-for="h in configHosts" :key="h" :value="h" />
      </datalist>
      <p class="text-xs text-muted">{{ texts.machineTargetHint }}</p>
      <p v-if="error" class="text-xs text-error" role="alert" data-test="add-machine-error">
        {{ error }}
      </p>
      <div class="flex justify-end gap-2">
        <Btn size="sm" variant="quiet" data-test="add-machine-back" @click="emit('cancel')">
          {{ texts.cancel }}
        </Btn>
        <Btn
          type="submit"
          size="sm"
          variant="primary"
          :disabled="busy || target.trim() === ''"
          data-test="add-machine-next"
        >
          {{ busy ? texts.checkingMachine : texts.next }}
        </Btn>
      </div>
    </form>

    <form
      v-else-if="step === 'confirm' && probe"
      class="flex flex-col gap-2"
      @submit.prevent="add()"
    >
      <p class="text-[13px]">{{ texts.confirmFingerprint }}</p>
      <div class="flex flex-col gap-0.5 rounded-lg border border-line bg-sunken px-3 py-2.5">
        <p class="text-[13px] font-medium break-all" data-test="add-machine-who">{{ who(probe) }}</p>
        <p class="font-mono text-xs break-all" data-test="add-machine-fingerprint">
          {{ probe.keyType }} {{ probe.fingerprint }}
        </p>
      </div>
      <label for="add-machine-name" class="text-xs font-medium text-muted">
        {{ texts.fieldName }}
      </label>
      <input
        id="add-machine-name"
        v-model="name"
        :class="input"
        data-test="add-machine-name"
        @input="typedName"
      />
      <p v-if="error" class="text-xs text-error" role="alert" data-test="add-machine-error">
        {{ error }}
      </p>
      <div class="flex justify-end gap-2">
        <Btn size="sm" variant="quiet" data-test="add-machine-reject" @click="backToTarget">
          {{ texts.cancel }}
        </Btn>
        <Btn
          type="submit"
          size="sm"
          variant="primary"
          :disabled="busy"
          data-test="add-machine-confirm"
        >
          {{ texts.addMachineConfirm }}
        </Btn>
      </div>
    </form>

    <div v-else-if="step === 'progress'" class="flex flex-col gap-3" data-test="add-machine-progress">
      <MachineProgress :job="jobState()" />
      <div class="flex justify-end">
        <Btn size="sm" :disabled="cancelling" data-test="add-machine-cancel" @click="cancel">
          {{ texts.cancel }}
        </Btn>
      </div>
    </div>

    <form
      v-else-if="step === 'password' && probe"
      class="flex flex-col gap-1.5"
      data-test="add-machine-password-form"
      @submit.prevent="submitPassword"
    >
      <label for="add-machine-password" class="text-xs font-medium text-muted">
        {{ texts.enterPasswordFor(`${probe.resolved.user}@${probe.resolved.host}`) }}
      </label>
      <!-- Not saved by the browser: it is used once and the core does not keep it. -->
      <input
        id="add-machine-password"
        ref="passwordInput"
        v-model="password"
        type="password"
        autocomplete="off"
        :class="input"
        data-test="add-machine-password"
      />
      <p class="text-xs text-muted">{{ texts.passwordUsedOnce }}</p>
      <p v-if="error" class="text-xs text-error" role="alert" data-test="add-machine-error">
        {{ error }}
      </p>
      <div class="flex justify-end gap-2">
        <Btn size="sm" variant="quiet" data-test="add-machine-back" @click="emit('cancel')">
          {{ texts.cancel }}
        </Btn>
        <Btn
          type="submit"
          size="sm"
          variant="primary"
          :disabled="busy || password === ''"
          data-test="add-machine-password-submit"
        >
          {{ texts.next }}
        </Btn>
      </div>
    </form>

    <div v-else-if="step === 'failed'" class="flex flex-col gap-2" data-test="add-machine-failed">
      <p class="text-[13px] text-error" role="alert" data-test="add-machine-failure">
        {{ failed?.message }}
      </p>
      <details v-if="failed?.log" class="text-xs" data-test="add-machine-log">
        <summary class="cursor-pointer text-muted">{{ texts.showLog }}</summary>
        <pre
          class="scroll-thin mt-1.5 max-h-60 overflow-auto rounded-lg border border-line bg-sunken p-2.5 font-mono text-[11.5px] whitespace-pre"
          >{{ failed.log }}</pre
        >
      </details>
      <div class="flex justify-end gap-2">
        <Btn size="sm" variant="quiet" data-test="add-machine-back" @click="emit('cancel')">
          {{ texts.cancel }}
        </Btn>
        <Btn size="sm" variant="primary" data-test="add-machine-retry" @click="backToTarget">
          {{ texts.tryAgain }}
        </Btn>
      </div>
    </div>
  </div>
</template>
