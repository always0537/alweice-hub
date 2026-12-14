// The machine of the conversation shown (PRD-33): ConversationView provides it, from the address,
// and every part of the conversation that calls the API asks that machine.
import { computed, inject, type ComputedRef, type InjectionKey } from 'vue'
import type { MachineId } from '../../api'

export const machineKey: InjectionKey<ComputedRef<MachineId>> = Symbol('machine')

/** The machine of the conversation shown; this one outside a conversation window. */
export function useMachine(): ComputedRef<MachineId> {
  return inject(machineKey, () => computed<MachineId>(() => 'local'), true)
}
