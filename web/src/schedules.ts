import { computed, onScopeDispose, reactive, ref, watch } from 'vue'
import {
  ApiError,
  deleteSchedule,
  listSchedules,
  pressSchedule,
  type MachineId,
  type Schedule,
  type ScheduleButton,
} from './api'
import { eventsState, onAgentEvent, onResync, type AgentEvent } from './events'
import { panelReady } from './files/panel'
import { lockState } from './lock'
import { onRemoteTick } from './remoteClock'
import { session } from './session'
import { detached } from './windows/me'

interface Reading {
  missed: AgentEvent[]
}

export const schedulesState = reactive({
  list: null as Schedule[] | null,
  isReading: false,
  hasTried: false,
  reads: 0,
})

const listSeq = ref<number | null>(null)
let reading: Reading | null = null
let isReadOwed = false

export const isFirstReadGoing = (): boolean =>
  schedulesState.isReading && !schedulesState.hasTried

export function resetSchedules(): void {
  reading = null
  isReadOwed = false
  listSeq.value = null
  Object.assign(schedulesState, { list: null, isReading: false, hasTried: false })
}

export const scheduleOf = (id: string): Schedule | null =>
  schedulesState.list?.find((s) => s.id === id) ?? null

function bySoonest(a: Schedule, b: Schedule): number {
  const isPaused = (s: Schedule) => Number(s.paused !== null)
  return (
    (a.nextAt ?? Infinity) - (b.nextAt ?? Infinity) ||
    isPaused(a) - isPaused(b) ||
    a.name.localeCompare(b.name) ||
    a.id.localeCompare(b.id)
  )
}

const sessionKey = (m: MachineId, id: string) => `${m}/${id}`

const bySession = computed(() => {
  const found = new Map<string, Schedule[]>()
  for (const s of [...(schedulesState.list ?? [])].sort(bySoonest)) {
    if (s.session === null) continue
    const key = sessionKey(s.machine, s.session)
    found.set(key, [...(found.get(key) ?? []), s])
  }
  return found
})

export const schedulesFor = (m: MachineId, session: string): Schedule[] =>
  bySession.value.get(sessionKey(m, session)) ?? []

function put(schedule: Schedule): void {
  const { list } = schedulesState
  if (list === null) return
  schedulesState.list = list.some((s) => s.id === schedule.id)
    ? list.map((s) => (s.id === schedule.id ? schedule : s))
    : [...list, schedule]
}

function drop(id: string): void {
  schedulesState.list = schedulesState.list?.filter((s) => s.id !== id) ?? null
}

function apply({ type, seq, data }: AgentEvent): void {
  if (listSeq.value === null || seq <= listSeq.value) return
  if (type === 'schedule.changed') put(data as Schedule)
  else drop((data as { id: string }).id)
}

export async function readSchedules(): Promise<void> {
  const mine: Reading = { missed: [] }
  reading = mine
  isReadOwed = false
  schedulesState.isReading = true
  try {
    const { schedules, seq } = await listSchedules()
    if (reading !== mine) return
    schedulesState.list = schedules
    listSeq.value = seq
    schedulesState.reads++
    mine.missed.forEach(apply)
  } catch {
    if (reading === mine) isReadOwed = true
  } finally {
    if (reading === mine) {
      reading = null
      schedulesState.isReading = false
      schedulesState.hasTried = true
    }
  }
}

function onScheduleEvent(e: AgentEvent): void {
  if (isReadOwed) return void readSchedules()
  reading?.missed.push(e)
  apply(e)
}

const isGone = (e: unknown) => e instanceof ApiError && e.code === 'SCHEDULE_NOT_FOUND'

export async function press(id: string, button: ScheduleButton): Promise<void> {
  const before = scheduleOf(id)
  try {
    const pressed = await pressSchedule(id, button)
    if (before !== null && scheduleOf(id) === before) put(pressed)
  } catch (e) {
    if (!isGone(e)) throw e
    drop(id)
  }
}

export async function remove(id: string): Promise<void> {
  try {
    await deleteSchedule(id)
  } catch (e) {
    if (!isGone(e)) throw e
  }
  drop(id)
}

export function startSchedules(): void {
  const isRunning = computed(() => panelReady() && !detached.value)
  const mayHaveMissedEvents = computed(
    () =>
      listSeq.value !== null && eventsState.since !== null && listSeq.value < eventsState.since,
  )
  const readWhileRunning = () => {
    if (isRunning.value) void readSchedules()
  }
  watch(isRunning, readWhileRunning, { immediate: true })
  watch(
    () => !session.signedIn || lockState.locked,
    (isShut) => {
      if (isShut) resetSchedules()
    },
  )
  watch(mayHaveMissedEvents, (may) => {
    if (may && reading === null) readWhileRunning()
  })
  const stops = [
    onAgentEvent((e) => {
      const isOfSchedules = e.type === 'schedule.changed' || e.type === 'schedule.removed'
      if (isOfSchedules && e.machine === 'local' && isRunning.value) onScheduleEvent(e)
    }),
    onResync(readWhileRunning),
    onRemoteTick(() => {
      if (isReadOwed) readWhileRunning()
    }),
  ]
  onScopeDispose(() => stops.forEach((stop) => stop()))
}
