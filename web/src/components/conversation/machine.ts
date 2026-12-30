import { computed, inject, type ComputedRef, type InjectionKey } from 'vue'
import type { MachineId } from '../../api'

export const machineKey: InjectionKey<ComputedRef<MachineId>> = Symbol('machine')

export function useMachine(): ComputedRef<MachineId> {
  return inject(machineKey, () => computed<MachineId>(() => 'local'), true)
}
