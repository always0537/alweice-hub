// What a part of the main area tells the components drawn in it (PRD-42).
import type { ComputedRef, InjectionKey } from 'vue'
import type { PartId } from './parts'

/**
 * The part a conversation is shown in. Only `ConversationView` provides it: a file picked in a
 * conversation opens in another part, one picked in a Markdown file does not.
 */
export const partKey: InjectionKey<ComputedRef<PartId>> = Symbol('part')
