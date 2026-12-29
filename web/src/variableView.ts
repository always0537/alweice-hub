// What the rows of the Variables page (PRD-68) share.
import { onScopeDispose, shallowRef } from 'vue'
import type { MachineId } from './api'
import { onVariablesChanged, type Variables } from './variables'

/** What came of asking for a value. */
export type AskedValue = { value: string } | { error: string }

/** The one value that is on screen. */
export interface ShownValue {
  of(name: string, agent: string | null): AskedValue | null
  /** Shows the value in place of the one shown, or hides it again. */
  toggle(name: string, agent: string | null): Promise<void>
  hide(): void
}

export interface VariablesContext {
  page: Variables
  shown: ShownValue
}

/** The only place a value that was asked for is in: gone with the scope this is called in. */
export function useShownValue(m: MachineId, valueOf: Variables['valueOf']): ShownValue {
  const shown = shallowRef<{ name: string; agent: string | null; asked: AskedValue } | null>(null)
  /** Goes up when an answer on its way is not wanted any more. */
  let turn = 0

  function hide() {
    turn++
    shown.value = null
  }
  const of = (name: string, agent: string | null) =>
    shown.value?.name === name && shown.value.agent === agent ? shown.value.asked : null

  onVariablesChanged(m, hide)
  onScopeDispose(hide)

  return {
    of,
    hide,
    async toggle(name, agent) {
      const asked = of(name, agent)
      hide()
      // An error has nothing to hide: the button asks again.
      if (asked !== null && 'value' in asked) return
      const mine = turn
      const answer = await valueOf(name, agent)
      if (mine === turn) shown.value = { name, agent, asked: answer }
    },
  }
}
