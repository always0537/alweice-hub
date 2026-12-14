// The machines the Hub manages (PRD-33): this one (`local`) first, then the others in the order
// they were added, with how the core's connection to each is, and the progress of each job that
// adds one. Only the state lives here; sessions.ts fills it (`GET /api/machines` and the
// `machine.*` events), as it does each machine's session list.
import { reactive } from 'vue'
import type { MachineId, MachineView } from './api'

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
})

/** The machine `id` on the list; `null` for `local` and for one not (or no longer) on it. */
export function machineOf(id: MachineId): MachineView | null {
  return machinesState.list.find((m) => m.id === id) ?? null
}

/** Forgets every other machine and job, as on signing out. */
export function resetMachines(): void {
  machinesState.list = []
  machinesState.order = ['local']
  machinesState.loaded = false
  machinesState.jobs = {}
  machinesState.localVersion = null
}
