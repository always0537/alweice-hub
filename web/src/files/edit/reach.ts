// Whether a file's machine can be asked for it now (PRD-40).
import type { MachineId } from '../../api'
import { machineOf, machinesState } from '../../machines'
import { editSupport } from './api'

/**
 * `unknown`: the machines were not read yet, also right after unlocking (locking forgets them);
 * that is not the machine being offline.
 */
export type Reach = 'ok' | 'offline' | 'incompatible' | 'outdated' | 'unknown'

export function reachOf(m: MachineId): Reach {
  if (m === 'local') return 'ok'
  const machine = machineOf(m)
  if (machine === null) return machinesState.loaded ? 'offline' : 'unknown'
  if (machine.state === 'connected' && machine.compatible !== true) return 'incompatible'
  return editSupport(m)
}
