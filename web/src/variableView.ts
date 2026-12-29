// What the rows of the Variables page (PRD-68) share.
import { nextTick, onScopeDispose, reactive, shallowRef } from 'vue'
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

/** `agent`: `null` is the shared value. */
export type VariableForm =
  | { kind: 'add' }
  | { kind: 'paste' }
  | { kind: 'value'; name: string; agent: string | null }

/** The one form that is open. */
export interface VariableForms {
  readonly open: VariableForm | null
  isOf(name: string, agent: string | null): boolean
  /** Opens `form` in place of the one open; `press` is on the button that has the focus after it. */
  show(form: VariableForm, press: Event): void
  close(): void
}

export interface VariablesContext {
  page: Variables
  shown: ShownValue
  forms: VariableForms
}

export function useVariableForms(): VariableForms {
  const open = shallowRef<VariableForm | null>(null)
  let opener: HTMLElement | null = null
  return {
    get open() {
      return open.value
    },
    isOf: (name, agent) =>
      open.value?.kind === 'value' && open.value.name === name && open.value.agent === agent,
    show(form, press) {
      opener = press.currentTarget as HTMLElement
      open.value = form
    },
    async close() {
      open.value = null
      await nextTick()
      opener?.focus()
    },
  }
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

/** Deleting the whole variable (`agent` is `null`) or the agent's own value of it. */
export function useRemoval(
  { page, shown, forms }: VariablesContext,
  which: () => { name: string; agent: string | null },
) {
  const state = reactive({ asking: false, error: null as string | null })
  let opener: HTMLElement | null = null

  async function stopAsking() {
    state.asking = false
    await nextTick()
    opener?.focus()
  }

  return {
    state,
    stopAsking,
    /** `press` is on the button that has the focus after it. */
    ask(press: Event) {
      if (page.busy) return
      opener = press.currentTarget as HTMLElement
      state.error = null
      state.asking = true
    },
    async remove() {
      if (page.busy) return
      state.error = null
      const { name, agent } = which()
      state.error = await page.remove(name, agent)
      if (state.error !== null) {
        if (state.asking) void stopAsking()
        return
      }
      state.asking = false
      shown.hide()
      const form = forms.open
      // Its form would bring back the row that is to go.
      if (form?.kind === 'value' && form.name === name && (agent === null || form.agent === agent)) {
        forms.close()
      }
    },
  }
}
