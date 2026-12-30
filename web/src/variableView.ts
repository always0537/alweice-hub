import { nextTick, onScopeDispose, reactive, shallowRef } from 'vue'
import type { MachineId } from './api'
import { onVariablesChanged, type Variables } from './variables'

export type AskedValue = { value: string } | { error: string }

export interface ShownValue {
  of(name: string, agent: string | null): AskedValue | null
  toggle(name: string, agent: string | null): Promise<void>
  hide(): void
}

export type VariableForm =
  | { kind: 'add' }
  | { kind: 'paste' }
  | { kind: 'value'; name: string; agent: string | null }

export interface VariableForms {
  readonly open: VariableForm | null
  isOf(name: string, agent: string | null): boolean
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
      if (asked !== null && 'value' in asked) return
      const mine = turn
      const answer = await valueOf(name, agent)
      if (mine === turn) shown.value = { name, agent, asked: answer }
    },
  }
}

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
      if (form?.kind === 'value' && form.name === name && (agent === null || form.agent === agent)) {
        forms.close()
      }
    },
  }
}
