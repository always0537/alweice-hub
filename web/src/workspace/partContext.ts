// What a part of the main area tells the components drawn in it (PRD-42).
import { computed, inject, type ComputedRef, type InjectionKey } from 'vue'
import type { PartId } from './parts'

/**
 * The part a conversation is shown in. Only `ConversationView` provides it: a file picked in a
 * conversation opens in another part, one picked in a Markdown file does not.
 */
export const partKey: InjectionKey<ComputedRef<PartId>> = Symbol('part')

/** Whether the part is the current one, which alone has the keyboard shortcuts of the page. */
export const inCurrentPartKey: InjectionKey<ComputedRef<boolean>> = Symbol('in current part')

/** Whether the component is in the current part; outside any part it counts as in it. */
export function useInCurrentPart(): ComputedRef<boolean> {
  return inject(inCurrentPartKey, () => computed(() => true), true)
}
