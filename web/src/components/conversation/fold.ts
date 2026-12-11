// How other parts of the conversation (search, for one) make an item visible when it sits in a
// folded turn or a folded group of tool calls. The conversation view provides it under
// `foldControlKey`; every item's element carries `data-index`, its position in the items.
import type { InjectionKey } from 'vue'

export interface FoldControl {
  /**
   * Makes `items[index]` visible: opens the turn and the group it is in (not the tool card
   * itself), and resolves once the page shows it. Where it is not drawn yet, the conversation
   * from it to the end is drawn first (PRD-14).
   */
  reveal(index: number): Promise<void>
  /** The element of `items[index]` on the page; `null` while it is not rendered. */
  elementOf(index: number): HTMLElement | null
}

export const foldControlKey: InjectionKey<FoldControl> = Symbol('foldControl')
