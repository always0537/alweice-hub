// The machines the Hub manages (PRD-33): this one (`local`) first, then the others in the order
// they were added, with how the core's connection to each is, and the progress of each job that
// adds one. Only the state lives here; sessions.ts fills it (`GET /api/machines` and the
// `machine.*` events), as it does each machine's session list.
import { reactive } from 'vue'
import type {
  LocalHub,
  MachineId,
  MachineList,
  MachineUpdateInfo,
  MachineView,
  UpdateBatch,
} from './api'

/** What the last `machine.add` event of a job said. */
export interface MachineJob {
  step?: string
  status: 'running' | 'done' | 'failed' | 'needs_password'
  /** The machine added, once `done`. */
  machine?: string
  error?: { code: string; message: string; log?: string }
}

export const machinesState = reactive({
  /** The other machines, in the order they were added; `local` is not on it. */
  list: [] as MachineView[],
  /** Every machine's id, `local` first. */
  order: ['local'] as MachineId[],
  /** Whether the list was read since signing in (an address of a machine not on it is gone). */
  loaded: false,
  /** Each job adding a machine, by job id. */
  jobs: {} as Record<string, MachineJob>,
  /** This machine's Hub version, shown beside another machine's that does not match; `null`
   *  until read. */
  localVersion: null as string | null,
  /** This machine's OS, for telling paths apart; `null` until read, and from a core too old to
   *  say. */
  localOs: null as 'linux' | 'windows' | null,
  // PRD-35. Only `GET /api/machines` has these: `machine.state` replaces a machine's view with
  // its data, which has none of them, so each machine's are kept apart from its view.
  /** The latest release this machine found; `null` when none. */
  latest: null as string | null,
  /** This machine's Hub; `null` until read. */
  local: null as LocalHub | null,
  /** The last update batch the core keeps. */
  batch: null as UpdateBatch | null,
  /** Each other machine's last update and whether a newer version is there for it. */
  updates: {} as Record<string, MachineUpdateInfo>,
})

/** The machine `id` on the list; `null` for `local` and for one not (or no longer) on it. */
export function machineOf(id: MachineId): MachineView | null {
  return machinesState.list.find((m) => m.id === id) ?? null
}

/**
 * Whether machine `m` can be read now: this one always; another one on the list when the core is
 * connected to it and its Hub's API is this one's.
 */
export function machineReady(m: MachineId): boolean {
  if (m === 'local') return true
  const x = machineOf(m)
  return x !== null && x.state === 'connected' && x.compatible === true
}

/** Forgets every other machine and job, as on signing out. */
export function resetMachines(): void {
  machinesState.list = []
  machinesState.order = ['local']
  machinesState.loaded = false
  machinesState.jobs = {}
  machinesState.localVersion = null
  machinesState.localOs = null
  machinesState.latest = null
  machinesState.local = null
  machinesState.batch = null
  machinesState.updates = {}
}

/** Puts what `GET /api/machines` says of the updates in place. */
export function setUpdateInfo(list: MachineList): void {
  // Left out by a core older than PRD-35 (and by tests that are not about updates).
  machinesState.latest = list.latest ?? null
  machinesState.local = list.local ?? null
  machinesState.batch = list.batch ?? null
  machinesState.updates = Object.fromEntries(
    list.machines.map((m) => [
      m.id,
      {
        update: m.update ?? null,
        hasUpdate: m.hasUpdate === true,
        newerThanLocal: m.newerThanLocal === true,
      },
    ]),
  )
}
