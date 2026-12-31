import type {
  LocalHub,
  MachineId,
  MachineUpdateInfo,
  MachineView,
  Session,
  Terminal,
  UpdateBatch,
  UpdateResult,
  UpdateWait,
} from './api'
import type { Transfer } from './files/transfers'
import { texts } from './texts'

export interface UpdateView {
  latest: string | null
  local: LocalHub | null
  updates: Record<string, MachineUpdateInfo>
  batch: UpdateBatch | null
}

export interface UpdatePlan {
  local: boolean
  machines: MachineId[]
}

const NO_INFO: MachineUpdateInfo = { update: null, hasUpdate: false, newerThanLocal: false }

export const infoOf = (st: UpdateView, id: MachineId): MachineUpdateInfo =>
  st.updates[id] ?? NO_INFO

export const updateOf = (st: UpdateView, id: MachineId): UpdateResult | null =>
  id === 'local' ? (st.local?.update ?? null) : infoOf(st, id).update

export function waitOf(st: UpdateView, id: MachineId): UpdateWait | null {
  const update = updateOf(st, id)
  return update?.status === 'waiting' ? update : null
}

export const isInstalling = (u: UpdateResult | null): boolean =>
  u?.status === 'running' && u.phase !== 'preparing'

export const isUnderway = (u: UpdateResult | null): boolean =>
  u?.status === 'running' || u?.status === 'waiting'

export const localHasUpdate = (st: UpdateView): boolean => st.local?.hasUpdate === true

const isLocalUnderway = (st: UpdateView): boolean => isUnderway(updateOf(st, 'local'))

export const canUpdateLocal = (st: UpdateView): boolean =>
  localHasUpdate(st) && !isLocalUnderway(st)

export const machineInstalling = (st: UpdateView, m: MachineId): boolean =>
  isInstalling(updateOf(st, m))

const remoteInstalling = (st: UpdateView): boolean =>
  Object.values(st.updates).some((info) => isInstalling(info.update))

function olderApi(st: UpdateView, m: MachineView): boolean {
  return !m.compatible && m.remoteApi !== null && st.local !== null && m.remoteApi < st.local.api
}

function newerApi(st: UpdateView, m: MachineView): boolean {
  return !m.compatible && m.remoteApi !== null && st.local !== null && m.remoteApi > st.local.api
}

export function canUpdate(st: UpdateView, m: MachineView): boolean {
  const info = infoOf(st, m.id)
  if (m.state !== 'connected' || isUnderway(info.update)) return false
  return (m.compatible && info.hasUpdate) || olderApi(st, m)
}

export function isNewerThanLocal(st: UpdateView, m: MachineView): boolean {
  if (m.state !== 'connected') return false
  return (m.compatible && infoOf(st, m.id).newerThanLocal) || newerApi(st, m)
}

export const canUpdateLocalFor = (st: UpdateView, m: MachineView): boolean =>
  isNewerThanLocal(st, m) && !isLocalUnderway(st)

export function updateAllPlan(st: UpdateView, machines: MachineView[]): UpdatePlan | null {
  const local = canUpdateLocal(st)
  const others = machines
    .filter((m) => {
      const info = infoOf(st, m.id)
      return (
        m.state === 'connected' && info.hasUpdate && !isUnderway(info.update) && !newerApi(st, m)
      )
    })
    .map((m) => m.id)
  return local || others.length > 0 ? { local, machines: others } : null
}

export function remoteUpdateBlocked(st: UpdateView): string | null {
  return machineInstalling(st, 'local') ? texts.waitForLocalUpdate : null
}

export function localUpdateBlocked(st: UpdateView): string | null {
  return remoteInstalling(st) ? texts.waitForRemoteUpdates : null
}

export function updateAllBlocked(st: UpdateView, plan: UpdatePlan): string | null {
  return remoteUpdateBlocked(st) ?? (plan.local ? localUpdateBlocked(st) : null)
}

const hasBackgroundWork = (s: Session): boolean =>
  s.background?.some(({ kind }) => kind !== 'scheduled') ?? false

const isWorking = (s: Session): boolean =>
  s.state === 'waiting' || s.turnRunning || hasBackgroundWork(s)

const runningCount = (sessions: Session[]): number =>
  sessions.filter((s) => s.state !== 'ended').length

const asksToStopFirst = (m: MachineView | null): boolean =>
  m === null || (m.features?.includes('gentle-update') ?? false)

export function conversationsText(m: MachineView | null, sessions: Session[]): string | null {
  const [n, say] = asksToStopFirst(m)
    ? [sessions.filter(isWorking).length, texts.workingConversations]
    : [runningCount(sessions), texts.runningConversations]
  return n > 0 ? say(n) : null
}

export const busyTerminals = (terminals: Terminal[]): Terminal[] =>
  terminals.filter((t) => t.state === 'running' && t.busy)

export function terminalsText(terminals: Terminal[]): string | null {
  const n = busyTerminals(terminals).length
  return n > 0 ? texts.busyTerminals(n) : null
}

export interface ResultText {
  label: string
  detail: string | null
}

export function resultText(
  st: UpdateView,
  m: MachineView | null,
  update: UpdateResult | null,
): ResultText | null {
  if (update === null) return null
  switch (update.status) {
    case 'running':
      return { label: texts.machineUpdating, detail: null }
    case 'waiting':
      return null
    case 'canceled':
      return { label: texts.updateCanceled, detail: null }
    case 'done':
      return { label: (m ? texts.updatedTo : texts.localUpdatedTo)(update.to), detail: null }
    case 'up_to_date':
      return {
        label: m && olderApi(st, m) ? texts.upToDateStillIncompatible : texts.upToDate,
        detail: null,
      }
    case 'failed':
      return { label: m ? texts.updateFailed : texts.localUpdateFailed, detail: update.message }
  }
}

export function confirmText(
  st: UpdateView,
  plan: UpdatePlan,
  nameOf: (id: MachineId) => string,
  conversationsOf: (id: MachineId) => string | null,
  terminalsOf: (id: MachineId) => string | null,
  paused: number,
): { localFirst: string | null; lines: string[]; transfers: string | null } {
  const behind = localHasUpdate(st) && plan.machines.length > 0
  const local = updatesLocal(st, plan)
  const ids: MachineId[] = [...(local ? ['local'] : []), ...plan.machines]
  const lines = ids.map((id) => {
    const parts = [texts.updateRestarts(id === 'local' ? texts.localMachine : nameOf(id))]
    if (id === 'local') parts.push(texts.localRestarts)
    parts.push(...[conversationsOf(id), terminalsOf(id)].filter((text) => text !== null))
    return parts.join(' ')
  })
  const localFirst = behind && st.latest !== null ? texts.localFirst(st.latest) : null
  return { localFirst, lines, transfers: paused > 0 ? texts.transfersPause(paused) : null }
}

export function updatesLocal(st: UpdateView, plan: UpdatePlan): boolean {
  return plan.local || (localHasUpdate(st) && plan.machines.length > 0)
}

export function transfersPausedBy(plan: UpdatePlan, list: Transfer[]): number {
  return list.filter(
    (t) =>
      (t.state === 'queued' || t.state === 'running' || t.state === 'waiting') &&
      (plan.local || plan.machines.includes(t.from) || plan.machines.includes(t.to)),
  ).length
}

export function updateErrorText(code: string, message: string): ResultText {
  switch (code) {
    case 'UPDATE_RUNNING':
      return { label: texts.updateRunning, detail: null }
    case 'MACHINE_OFFLINE':
      return { label: texts.updateMachineOffline, detail: null }
    case 'NOTHING_TO_UPDATE':
      return { label: texts.nothingToUpdate, detail: null }
    case 'UPDATE_START_FAILED':
      return { label: texts.updateFailed, detail: message }
    default:
      return { label: message, detail: null }
  }
}

export function batchText(
  st: UpdateView,
  nameOf: (id: MachineId) => string,
): ResultText | null {
  const batch = st.batch
  if (batch === null) return null
  const localUpdate = updateOf(st, 'local')
  if (batch.local && localUpdate?.status === 'failed') {
    return { label: texts.localUpdateFailed, detail: localUpdate.message }
  }
  const ids = [
    ...(batch.local ? ['local'] : []),
    ...batch.machines.filter((id) => id in st.updates),
  ]
  const results = ids
    .map((id) => ({ id, update: updateOf(st, id) }))
    .filter(({ update }) => update !== null || !batch.started)
  if (results.some(({ update }) => update === null || isUnderway(update))) {
    return { label: texts.batchRunning, detail: null }
  }
  if (results.length === 0) return null
  const count = (status: string) => results.filter(({ update }) => update?.status === status)
  const namesOf = (status: string) =>
    count(status).map(({ id }) => (id === 'local' ? texts.localMachine : nameOf(id)))
  return {
    label: texts.batchSummary(
      count('done').length,
      count('up_to_date').length,
      namesOf('failed'),
      namesOf('canceled'),
    ),
    detail: null,
  }
}
