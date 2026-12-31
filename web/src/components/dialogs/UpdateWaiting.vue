<script setup lang="ts">
import { computed, ref } from 'vue'
import {
  ApiError,
  cancelUpdate,
  type MachineId,
  type StillWorking,
  updateNow,
  type UpdateWait,
} from '../../api'
import { machineOf } from '../../machines'
import { session } from '../../session'
import { refreshUpdatesSoon } from '../../sessions'
import { terminalsOf } from '../../terminals'
import { texts } from '../../texts'
import { closeDialog } from '../../ui'
import { busyTerminals, type ResultText, updateErrorText } from '../../update'
import { openSession } from '../../workspace/tabs'
import Btn from '../ui/Btn.vue'

const { machine, wait } = defineProps<{ machine: MachineId; wait: UpdateWait }>()

const isHeld = computed(() => wait.for !== null)
const terminals = computed(() =>
  isHeld.value ? [] : busyTerminals(terminalsOf(machine).terminals ?? []),
)
const title = computed(() => {
  if (wait.for === null) return texts.waitingToStop(wait.sessions.length, wait.to)
  const name = machineOf(wait.for)?.name
  return name === undefined ? texts.waitForRemoteUpdates : texts.waitingForMachine(name)
})

function reasonOf(s: StillWorking): string {
  if (s.needsYou) return texts.needsYou
  return s.turn ? texts.statusMark.working : texts.backgroundTasks(s.background)
}

const busy = ref(false)
const error = ref<ResultText | null>(null)

async function press(send: (m: MachineId) => Promise<void>) {
  if (busy.value) return
  busy.value = true
  error.value = null
  try {
    await send(machine)
  } catch (e) {
    if (!session.signedIn || !(e instanceof ApiError)) return
    if (e.code === 'NOT_WAITING') refreshUpdatesSoon()
    else error.value = updateErrorText(e.code, e.message)
  } finally {
    busy.value = false
  }
}

function openIt(s: StillWorking) {
  closeDialog()
  openSession(machine, s.id)
}
</script>

<template>
  <div
    class="flex flex-col gap-2 rounded-lg border border-line bg-sunken px-3 py-2.5"
    data-test="update-waiting"
  >
    <p class="text-[13px] font-medium" data-test="update-waiting-title">{{ title }}</p>
    <div class="flex flex-wrap items-center gap-2">
      <Btn
        size="sm"
        variant="primary"
        :disabled="busy || isHeld"
        data-test="update-now"
        @click="press(updateNow)"
      >
        {{ texts.updateNow }}
      </Btn>
      <Btn size="sm" :disabled="busy" data-test="update-wait-cancel" @click="press(cancelUpdate)">
        {{ texts.cancel }}
      </Btn>
      <p v-if="error" class="text-xs text-error" role="alert" data-test="update-wait-error">
        <span>{{ error.label }}</span>
        <span v-if="error.detail" class="block whitespace-pre-line">{{ error.detail }}</span>
      </p>
    </div>
    <ul v-if="!isHeld" class="flex flex-col">
      <li v-for="s in wait.sessions" :key="s.id">
        <button
          type="button"
          class="flex w-full min-w-0 items-baseline gap-2 rounded-md px-1.5 py-1 text-left text-[13px] hover:bg-surface-hover"
          data-test="update-waiting-session"
          :data-id="s.id"
          @click="openIt(s)"
        >
          <span class="min-w-0 truncate" data-test="update-waiting-name">{{
            s.title || texts.untitledConversation
          }}</span>
          <span class="shrink-0 text-xs text-muted" data-test="update-waiting-agent">{{
            s.agent
          }}</span>
          <span
            class="ml-auto shrink-0 text-xs"
            :class="s.needsYou ? 'font-medium text-fg' : 'text-muted'"
            data-test="update-waiting-reason"
            >{{ reasonOf(s) }}</span
          >
        </button>
      </li>
    </ul>
    <div v-if="terminals.length > 0" class="px-1.5 text-[13px]" data-test="update-waiting-terminals">
      <p class="font-medium">{{ texts.terminals }}</p>
      <ul>
        <li v-for="t in terminals" :key="t.id" class="truncate py-1" data-test="update-waiting-terminal">
          {{ t.name }}
        </li>
      </ul>
      <p class="text-xs text-muted">{{ texts.updateEndsTerminals }}</p>
    </div>
  </div>
</template>
