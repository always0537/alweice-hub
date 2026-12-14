<script setup lang="ts">
// Adding a machine (PRD-33 acceptance 1): an SSH target (a Host of `~/.ssh/config`, offered as
// suggestions, or `user@host[:port]`), then the host key the core read there, which the user
// checks before anything is trusted (ADR-33-3), with the name to give it. Messages from the core
// are shown as it wrote them, and the step stays open to change and try again.
import { onMounted, ref, useId } from 'vue'
import { addMachine, ApiError, listMachines, probeTarget, type TargetProbe } from '../../api'
import { session } from '../../session'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'

const emit = defineEmits<{ cancel: [] }>()

type Step = 'target' | 'confirm' | 'progress'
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

/** The host key was not the expected one, or the user changed their mind: back to the target. */
function backToTarget() {
  step.value = 'target'
  probe.value = null
  error.value = ''
}

async function add() {
  if (busy.value || !probe.value) return
  busy.value = true
  error.value = ''
  try {
    job.value = (await addMachine(probe.value.probe, name.value)).job
    step.value = 'progress'
  } catch (e) {
    const message = failure(e) ?? ''
    // The check is over (it lasts 10 minutes): the target has to be checked again.
    if (e instanceof ApiError && e.code === 'PROBE_EXPIRED') backToTarget()
    error.value = message
  } finally {
    busy.value = false
  }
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
      @submit.prevent="add"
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

    <div v-else-if="step === 'progress'" data-test="add-machine-progress" />
  </div>
</template>
