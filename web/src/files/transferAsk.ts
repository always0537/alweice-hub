// Asking, before a cut is pasted on another machine, what becomes of the originals its machine
// cannot keep in a trash (PRD-39 decision 14). Closing the question pastes nothing. One question
// is asked at a time: one asked meanwhile (another paste) waits for it.
import { reactive } from 'vue'
import { baseName } from '../paths'

export type NoTrashAnswer = 'delete' | 'keep'

interface Asking {
  machine: string
  names: string[]
  resolve: (a: NoTrashAnswer | null) => void
}

/** The question while it is asked. `NoTrashAsk` shows it. */
export const noTrashAsk = reactive({
  machine: null as string | null,
  names: [] as string[],
})
let current: Asking | null = null
const waiting: Asking[] = []

function show(a: Asking | null) {
  current = a
  noTrashAsk.machine = a?.machine ?? null
  noTrashAsk.names = a?.names ?? []
}

/** Answers the question shown; `null` for closing it. The next one waiting is shown then. */
export function answerNoTrash(answer: NoTrashAnswer | null): void {
  const a = current
  show(waiting.shift() ?? null)
  a?.resolve(answer)
}

/** Closes the question shown and every one waiting, as the panel goes away. */
export function closeNoTrash(): void {
  const all = [...(current ? [current] : []), ...waiting.splice(0)]
  show(null)
  for (const a of all) a.resolve(null)
}

/**
 * Asks what to do with `paths` of the machine named `machineName` once they are copied: deleted
 * forever, or kept where they are; `null` when the question was closed.
 */
export function askNoTrash(machineName: string, paths: string[]): Promise<NoTrashAnswer | null> {
  return new Promise((resolve) => {
    const a: Asking = { machine: machineName, names: paths.map(baseName), resolve }
    if (current === null) show(a)
    else waiting.push(a)
  })
}
