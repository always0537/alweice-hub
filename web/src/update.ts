// Which update buttons a machine gets and what they update (PRD-35). The core compares the
// versions (DESIGN I6): a newer version is there when it says `hasUpdate`, another machine is
// newer than this one when it says `newerThanLocal`. Only the API numbers, which tell whether two
// Hubs can work together, are compared here.
import type {
  LocalHub,
  MachineId,
  MachineUpdateInfo,
  MachineView,
  Session,
  UpdateBatch,
  UpdateResult,
} from './api'
import type { Transfer } from './files/transfers'
import { texts } from './texts'

/** What the rules read: `machinesState`'s update fields. */
export interface UpdateView {
  latest: string | null
  local: LocalHub | null
  updates: Record<string, MachineUpdateInfo>
  batch: UpdateBatch | null
}

/** What `POST /api/update` is asked to update. */
export interface UpdatePlan {
  local: boolean
  machines: MachineId[]
}

const NO_INFO: MachineUpdateInfo = { update: null, hasUpdate: false, newerThanLocal: false }

export const infoOf = (st: UpdateView, id: MachineId): MachineUpdateInfo =>
  st.updates[id] ?? NO_INFO

export const isRunning = (u: UpdateResult | null | undefined): boolean => u?.status === 'running'

export const localHasUpdate = (st: UpdateView): boolean => st.local?.hasUpdate === true

export const localRunning = (st: UpdateView): boolean => isRunning(st.local?.update)

/** Whether any other machine's Hub is updating. */
export const remoteRunning = (st: UpdateView): boolean =>
  Object.values(st.updates).some((info) => isRunning(info.update))

export const machineUpdating = (st: UpdateView, m: MachineId): boolean =>
  isRunning(infoOf(st, m).update)

/** Whether `m`'s Hub is older than this one's in the way that keeps them apart. */
function olderApi(st: UpdateView, m: MachineView): boolean {
  return !m.compatible && m.remoteApi !== null && st.local !== null && m.remoteApi < st.local.api
}

/** Whether `m`'s Hub is newer than this one's in the way that keeps them apart. */
function newerApi(st: UpdateView, m: MachineView): boolean {
  return !m.compatible && m.remoteApi !== null && st.local !== null && m.remoteApi > st.local.api
}

/**
 * Whether `m` gets Update: it is connected and not updating, and either has a newer version or
 * has an older API than this one (then whatever its version, PRD decision 16).
 */
export function canUpdate(st: UpdateView, m: MachineView): boolean {
  const info = infoOf(st, m.id)
  if (m.state !== 'connected' || isRunning(info.update)) return false
  return (m.compatible && info.hasUpdate) || olderApi(st, m)
}

/** Whether `m` says it is newer than this computer and gets Update this computer. */
export function canUpdateLocalFor(st: UpdateView, m: MachineView): boolean {
  if (m.state !== 'connected') return false
  return (m.compatible && infoOf(st, m.id).newerThanLocal) || newerApi(st, m)
}

/**
 * What Update all updates: this machine when it has a newer version, and every other machine
 * connected, with a newer version and not updating, but those with a newer API (updating them
 * would not bring them closer to this one); `null` when there is nothing.
 */
export function updateAllPlan(st: UpdateView, machines: MachineView[]): UpdatePlan | null {
  const local = localHasUpdate(st)
  const others = machines
    .filter((m) => {
      const info = infoOf(st, m.id)
      return (
        m.state === 'connected' && info.hasUpdate && !isRunning(info.update) && !newerApi(st, m)
      )
    })
    .map((m) => m.id)
  return local || others.length > 0 ? { local, machines: others } : null
}

/**
 * Why an Update button that updates other machines is disabled: they wait while this machine
 * updates (PRD acceptance 5); `null` when it is not.
 */
export function remoteUpdateBlocked(st: UpdateView): string | null {
  return localRunning(st) ? texts.waitForLocalUpdate : null
}

/**
 * Why a button that updates this machine is disabled: it waits until no other machine is
 * updating (U1); `null` when it is not.
 */
export function localUpdateBlocked(st: UpdateView): string | null {
  return remoteRunning(st) ? texts.waitForRemoteUpdates : null
}

/** Why Update all is disabled; `null` when it is not. */
export function updateAllBlocked(st: UpdateView, plan: UpdatePlan): string | null {
  return remoteUpdateBlocked(st) ?? (plan.local ? localUpdateBlocked(st) : null)
}

/**
 * How many conversations a restart of the machine's Hub ends: those whose agent CLI runs
 * (`running` or `waiting`); none while the list is not known.
 */
export function runningCount(sessions: Session[] | null): number {
  return sessions?.filter((s) => s.state !== 'ended').length ?? 0
}

/** A machine's last update result, as its row says it: a label, and the core's words if any. */
export interface ResultText {
  label: string
  detail: string | null
}

/**
 * `update` as `m`'s row says it; `m` is `null` for this machine. Already up to date while the
 * API still differs says so (PRD acceptance 7).
 */
export function resultText(
  st: UpdateView,
  m: MachineView | null,
  update: UpdateResult | null,
): ResultText | null {
  if (update === null) return null
  switch (update.status) {
    case 'running':
      return { label: texts.machineUpdating, detail: null }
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

/**
 * What the question before an update says: first, when this machine is behind and others are to
 * be updated, that it is updated first (the core does so, PRD acceptance 10); then a line for
 * each machine whose Hub restarts, with the conversations that ends; then, when `paused` (from
 * `transfersPausedBy`) is not 0, that many transfers pause.
 */
export function confirmText(
  st: UpdateView,
  plan: UpdatePlan,
  nameOf: (id: MachineId) => string,
  runningOf: (id: MachineId) => number,
  paused: number,
): { localFirst: string | null; lines: string[]; transfers: string | null } {
  const behind = localHasUpdate(st) && plan.machines.length > 0
  const local = updatesLocal(st, plan)
  const ids: MachineId[] = [...(local ? ['local'] : []), ...plan.machines]
  const lines = ids.map((id) => {
    const parts = [texts.updateRestarts(id === 'local' ? texts.localMachine : nameOf(id))]
    if (id === 'local') parts.push(texts.localRestarts)
    const n = runningOf(id)
    if (n > 0) parts.push(texts.runningConversations(n))
    return parts.join(' ')
  })
  const localFirst = behind && st.latest !== null ? texts.localFirst(st.latest) : null
  return { localFirst, lines, transfers: paused > 0 ? texts.transfersPause(paused) : null }
}

/**
 * Whether updating `plan` restarts this computer's Hub: asked to, or behind while others are
 * updated (the core updates it first then).
 */
export function updatesLocal(st: UpdateView, plan: UpdatePlan): boolean {
  return plan.local || (localHasUpdate(st) && plan.machines.length > 0)
}

/**
 * How many unfinished transfers updating `plan` pauses: every one when this computer's Hub, which
 * runs them all, restarts; otherwise those from or to a machine updated, each once.
 */
export function transfersPausedBy(plan: UpdatePlan, list: Transfer[]): number {
  return list.filter(
    (t) =>
      (t.state === 'queued' || t.state === 'running' || t.state === 'waiting') &&
      (plan.local || plan.machines.includes(t.from) || plan.machines.includes(t.to)),
  ).length
}

/** The core's refusal of `POST /api/update` as the question shows it. */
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

/**
 * How the last batch went, while the core keeps it: Updating… until every machine of it has its
 * result (one not started yet has none), then how many were updated and which failed. When this
 * machine failed first, the others were left alone: that is what it says. A machine removed
 * since is left out, and so is one without a result once the batch has started (its connection
 * was lost while it updated, PRD decision 19); with none left, there is nothing to say.
 */
export function batchText(
  st: UpdateView,
  nameOf: (id: MachineId) => string,
): ResultText | null {
  const batch = st.batch
  if (batch === null) return null
  const localUpdate = st.local?.update ?? null
  if (batch.local && localUpdate?.status === 'failed') {
    return { label: texts.localUpdateFailed, detail: localUpdate.message }
  }
  const ids = [
    ...(batch.local ? ['local'] : []),
    ...batch.machines.filter((id) => id in st.updates),
  ]
  const results = ids
    .map((id) => ({
      id,
      update: id === 'local' ? localUpdate : infoOf(st, id).update,
    }))
    .filter(({ update }) => update !== null || !batch.started)
  if (results.some(({ update }) => update === null || update.status === 'running')) {
    return { label: texts.batchRunning, detail: null }
  }
  if (results.length === 0) return null
  const count = (status: string) => results.filter(({ update }) => update?.status === status)
  return {
    label: texts.batchSummary(
      count('done').length,
      count('up_to_date').length,
      count('failed').map(({ id }) => (id === 'local' ? texts.localMachine : nameOf(id))),
    ),
    detail: null,
  }
}
