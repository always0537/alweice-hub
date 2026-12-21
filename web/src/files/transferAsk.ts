// Asking, before a cut is pasted on another machine, what becomes of the originals its machine
// cannot keep in a trash (PRD-39 decision 14). Closing the question pastes nothing.
import { reactive } from 'vue'

export type NoTrashAnswer = 'delete' | 'keep'

/** The question while it is asked. `NoTrashAsk` shows it. */
export const noTrashAsk = reactive({
  machine: null as string | null,
  names: [] as string[],
})
let answerAsk: ((a: NoTrashAnswer | null) => void) | null = null

const lastName = (path: string) =>
  path
    .split(/[\\/]/)
    .filter((n) => n !== '')
    .at(-1) ?? path

/** Answers the question asked; `null` for closing it. */
export function answerNoTrash(answer: NoTrashAnswer | null): void {
  const resolve = answerAsk
  answerAsk = null
  noTrashAsk.machine = null
  noTrashAsk.names = []
  resolve?.(answer)
}

/**
 * Asks what to do with `paths` of the machine named `machineName` once they are copied: deleted
 * forever, or kept where they are; `null` when the question was closed.
 */
export function askNoTrash(machineName: string, paths: string[]): Promise<NoTrashAnswer | null> {
  answerNoTrash(null)
  noTrashAsk.names = paths.map(lastName)
  noTrashAsk.machine = machineName
  return new Promise((resolve) => (answerAsk = resolve))
}
