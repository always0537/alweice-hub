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
  UpdateResult,
} from './api'
import { texts } from './texts'

/** What the rules read: `machinesState`'s update fields. */
export interface UpdateView {
  latest: string | null
  local: LocalHub | null
  updates: Record<string, MachineUpdateInfo>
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
