import { computed, inject, type ComputedRef, type InjectionKey } from 'vue'
import type { PartId } from './parts'

export const partKey: InjectionKey<ComputedRef<PartId>> = Symbol('part')

export const inCurrentPartKey: InjectionKey<ComputedRef<boolean>> = Symbol('in current part')

export function useInCurrentPart(): ComputedRef<boolean> {
  return inject(inCurrentPartKey, () => computed(() => true), true)
}
