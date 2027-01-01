<script setup lang="ts">
import { computed, nextTick, ref, useTemplateRef, watch } from 'vue'
import { reasonOf } from '../../api'
import { machinesState } from '../../machines'
import { useNow } from '../../now'
import { press, remove, scheduleOf, schedulesFor, schedulesState } from '../../schedules'
import { momentText, whenText } from '../../scheduleTimes'
import { nextText, nowText } from '../../scheduleWords'
import { sessionsOf, titleOf } from '../../sessions'
import { sessionAt } from '../../teams'
import { texts } from '../../texts'
import { openSchedule, setDrawer } from '../../ui'
import { openSession } from '../../workspace/tabs'
import Btn from '../ui/Btn.vue'
import Modal from '../ui/Modal.vue'

const { id } = defineProps<{ id: string }>()
const emit = defineEmits<{ close: [] }>()

const now = useNow(30_000)
const schedule = computed(() => scheduleOf(id))

watch(
  () => schedule.value === null && !schedulesState.isReading,
  (isGone) => {
    if (isGone) emit('close')
  },
  { immediate: true },
)

const others = computed(() => {
  const { machine, session } = schedule.value ?? {}
  if (!machine || !session) return []
  return schedulesFor(machine, session).filter((other) => other.id !== id)
})

const next = computed(() => {
  const s = schedule.value
  if (s === null || (s.paused === null && s.nextAt === null)) return null
  const words = nextText(s, now.value)
  return s.paused !== null ? words : texts.scheduleNext(words)
})
const doing = computed(() => (schedule.value ? nowText(schedule.value) : null))

const agent = computed(() => {
  const { machine = 'local', agentId, agentName } = schedule.value ?? {}
  return sessionsOf(machine).agents?.find((a) => a.id === agentId)?.name ?? agentName
})
const elsewhere = computed(() => {
  const { machine, machineName } = schedule.value ?? {}
  return machine === 'local' ? null : machineName
})
const details = computed(() =>
  [agent.value, schedule.value?.model, elsewhere.value].filter(Boolean).join(' · '),
)

const sessionHere = (session: string | null | undefined) =>
  schedule.value && session ? sessionAt({ machine: schedule.value.machine, id: session }) : null
const target = computed(() => sessionHere(schedule.value?.session))
const isTargetUnread = computed(() => {
  const { machine = 'local' } = schedule.value ?? {}
  const isMachineGone = machinesState.loaded && !machinesState.order.includes(machine)
  return !isMachineGone && sessionsOf(machine).sessions === null
})

const check = computed(() => {
  const last = schedule.value?.lastCheck
  return last ? `${momentText(last.at, now.value)} · ${texts.scheduleCheck[last.state]}` : null
})
const run = computed(() => {
  const last = schedule.value?.lastRun
  if (!last) return null
  const words = [momentText(last.at, now.value), texts.scheduleRun[last.state]]
  return [...words, ...(last.late ? [texts.scheduleLate] : [])].join(' · ')
})
const openableRun = computed(() => sessionHere(schedule.value?.lastRun?.session))

function open(session: string) {
  openSession(schedule.value!.machine, session)
  setDrawer(false)
  emit('close')
}

const isBusy = ref(false)
const error = ref('')
const isConfirming = ref(false)
const deleteButton = useTemplateRef<InstanceType<typeof Btn>>('deleteButton')
const cancelButton = useTemplateRef<InstanceType<typeof Btn>>('cancelButton')

watch(
  () => id,
  () => {
    error.value = ''
    isConfirming.value = false
  },
)

async function act(what: () => Promise<void>) {
  const mine = id
  isBusy.value = true
  error.value = ''
  try {
    await what()
  } catch (e) {
    if (mine === id) error.value = reasonOf(e)
  } finally {
    isBusy.value = false
  }
}

async function confirm(is: boolean) {
  isConfirming.value = is
  error.value = ''
  await nextTick()
  const button = is ? cancelButton.value : deleteButton.value
  ;(button?.$el as HTMLElement | undefined)?.focus()
}

function leaveConfirming(): boolean {
  if (!isConfirming.value) return false
  void confirm(false)
  return true
}

const label = 'text-[12px] font-medium text-muted'
const quiet = 'text-[12.5px] text-muted'
const why = 'mt-0.5 text-[12.5px] break-words whitespace-pre-wrap text-muted'
const link = 'max-w-full text-left break-words text-accent hover:underline'
</script>

<template>
  <Modal
    v-if="schedule"
    :title="schedule.name"
    full-on-narrow
    :on-escape="leaveConfirming"
    data-test="schedule-dialog"
    @close="emit('close')"
  >
    <div v-if="isConfirming" class="text-[13.5px]" data-test="schedule-confirm">
      <p class="font-medium">{{ texts.deleteScheduleConfirm }}</p>
      <p class="mt-1 text-muted">{{ texts.deleteScheduleNote }}</p>
    </div>
    <template v-else>
      <ul
        v-if="others.length > 0"
        class="mb-4 flex flex-col gap-1 border-b border-line pb-3"
        :aria-label="texts.otherSchedules"
      >
        <li v-for="other in others" :key="other.id">
          <button
            type="button"
            class="flex w-full min-w-0 items-center gap-2 rounded-md px-2 py-1 text-left text-[13px] hover:bg-sunken"
            data-test="schedule-other"
            @click="openSchedule(other.id)"
          >
            <span class="min-w-0 flex-1 truncate">{{ other.name }}</span>
            <span class="shrink-0 font-mono text-[11px] text-muted">{{ nextText(other, now) }}</span>
          </button>
        </li>
      </ul>
      <dl
        class="grid grid-cols-[5.5rem_minmax(0,1fr)] gap-x-3 gap-y-3.5 text-[13.5px] max-md:grid-cols-1 max-md:gap-y-1 max-md:[&>dd]:mb-3"
      >
        <dt :class="label">{{ texts.scheduleWhen }}</dt>
        <dd data-test="schedule-when">
          <p>{{ whenText(schedule) }}</p>
          <p v-if="next !== null" :class="quiet">{{ next }}</p>
          <p v-if="schedule.paused?.why" :class="why">{{ schedule.paused.why }}</p>
          <p v-if="doing !== null" :class="quiet" data-test="schedule-now">{{ doing }}</p>
        </dd>

        <dt :class="label">{{ texts.scheduleFor }}</dt>
        <dd data-test="schedule-for">
          <p v-if="schedule.cwd !== null" class="font-mono text-[12.5px] break-all">
            {{ schedule.cwd }}
          </p>
          <button
            v-else-if="target"
            type="button"
            :class="link"
            data-test="schedule-target"
            @click="open(target.id)"
          >
            {{ titleOf(target) }}
          </button>
          <p v-else :class="quiet">
            {{ isTargetUnread ? texts.loading : texts.scheduleConversationGone }}
          </p>
          <p v-if="details !== ''" :class="quiet">{{ details }}</p>
        </dd>

        <template v-if="schedule.script">
          <dt :class="label">{{ texts.scheduleScript }}</dt>
          <dd data-test="schedule-script">
            <div class="rounded-md bg-sunken px-2.5 py-1.5 font-mono text-[12.5px]">
              <code
                v-for="(part, i) in schedule.script"
                :key="i"
                class="block break-all whitespace-pre-wrap"
                data-test="schedule-script-part"
                >{{ part }}</code
              >
            </div>
            <p class="mt-1" :class="quiet">
              {{ texts.scheduleStopsAfter(schedule.scriptMinutes) }}
            </p>
          </dd>
        </template>

        <dt :class="label">{{ texts.scheduleTask }}</dt>
        <dd class="break-words whitespace-pre-wrap" data-test="schedule-task">{{ schedule.task }}</dd>

        <template v-if="schedule.script">
          <dt :class="label">{{ texts.scheduleLastCheck }}</dt>
          <dd data-test="schedule-check">
            <p>{{ check ?? texts.scheduleNotYet }}</p>
            <p v-if="schedule.lastCheck?.why" :class="why">{{ schedule.lastCheck.why }}</p>
          </dd>
        </template>

        <dt :class="label">{{ texts.scheduleLastRun }}</dt>
        <dd data-test="schedule-run">
          <button
            v-if="openableRun"
            type="button"
            :class="link"
            data-test="schedule-run-open"
            @click="open(openableRun.id)"
          >
            {{ run }}
          </button>
          <p v-else>{{ run ?? texts.scheduleNotYet }}</p>
          <p v-if="schedule.lastRun?.why" :class="why">{{ schedule.lastRun.why }}</p>
        </dd>
      </dl>
    </template>
    <template #footer>
      <div class="flex w-full min-w-0 flex-wrap items-center justify-end gap-2">
        <p
          v-if="error"
          class="w-full text-[13px] break-words text-error"
          role="alert"
          data-test="schedule-error"
        >
          {{ error }}
        </p>
        <template v-if="isConfirming">
          <Btn ref="cancelButton" data-test="schedule-keep" @click="confirm(false)">{{
            texts.cancel
          }}</Btn>
          <Btn
            variant="primary"
            :disabled="isBusy"
            data-test="schedule-confirm-delete"
            @click="act(() => remove(id))"
            >{{ texts.deleteSchedule }}</Btn
          >
        </template>
        <template v-else>
          <Btn
            ref="deleteButton"
            variant="quiet"
            class="mr-auto"
            :disabled="isBusy"
            data-test="schedule-delete"
            @click="confirm(true)"
            >{{ texts.deleteSchedule }}</Btn
          >
          <Btn
            :disabled="isBusy"
            data-test="schedule-pause"
            @click="act(() => press(id, schedule?.paused ? 'resume' : 'pause'))"
            >{{ schedule.paused ? texts.resumeSchedule : texts.pauseSchedule }}</Btn
          >
          <Btn
            variant="primary"
            :disabled="isBusy"
            data-test="schedule-run-now"
            @click="act(() => press(id, 'run'))"
            >{{ texts.runScheduleNow }}</Btn
          >
        </template>
      </div>
    </template>
  </Modal>
</template>
