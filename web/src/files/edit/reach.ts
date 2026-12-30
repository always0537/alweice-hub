import type { MachineId } from '../../api'
import { machineOf, machinesState } from '../../machines'
import { editSupport } from './api'

export type Reach = 'ok' | 'offline' | 'incompatible' | 'outdated' | 'unknown'

export const hub = {
  down: false,
  held: false,
}

export function reachOf(m: MachineId): Reach {
  if (m === 'local') return 'ok'
  const machine = machineOf(m)
  if (machine === null) return machinesState.loaded ? 'offline' : 'unknown'
  if (machine.state === 'connected' && machine.compatible !== true) return 'incompatible'
  return editSupport(m)
}
