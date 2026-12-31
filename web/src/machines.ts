import { reactive } from 'vue'
import type {
  LocalHub,
  MachineId,
  MachineList,
  MachineUpdateInfo,
  MachineView,
  UpdateBatch,
} from './api'

export interface MachineJob {
  step?: string
  status: 'running' | 'done' | 'failed' | 'needs_password'
  machine?: string
  error?: { code: string; message: string; log?: string }
}

export const machinesState = reactive({
  list: [] as MachineView[],
  order: ['local'] as MachineId[],
  loaded: false,
  jobs: {} as Record<string, MachineJob>,
  localVersion: null as string | null,
  localOs: null as 'linux' | 'windows' | null,
  localFeatures: [] as string[],
  hubId: null as string | null,
  latest: null as string | null,
  local: null as LocalHub | null,
  batch: null as UpdateBatch | null,
  updates: {} as Record<string, MachineUpdateInfo>,
})

export function machineOf(id: MachineId): MachineView | null {
  return machinesState.list.find((m) => m.id === id) ?? null
}

export function machineReady(m: MachineId): boolean {
  if (m === 'local') return true
  const x = machineOf(m)
  return x !== null && x.state === 'connected' && x.compatible === true
}

export function machineUnusable(m: MachineId): boolean {
  const view = machineOf(m)
  return view !== null && (view.state === 'offline' || !view.compatible)
}

export function resetMachines(): void {
  machinesState.list = []
  machinesState.order = ['local']
  machinesState.loaded = false
  machinesState.jobs = {}
  machinesState.localVersion = null
  machinesState.localOs = null
  machinesState.localFeatures = []
  machinesState.hubId = null
  machinesState.latest = null
  machinesState.local = null
  machinesState.batch = null
  machinesState.updates = {}
}

export function setUpdateInfo(list: MachineList): void {
  machinesState.latest = list.latest ?? null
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
  machinesState.local = list.local ?? null
}
