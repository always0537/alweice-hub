// Asking about name conflicts (PRD-38), one at a time in one dialog (`ConflictDialog.vue`) for
// pastes, uploads and restores alike. One question set is asked at a time; another asked
// meanwhile waits for it.
import { markRaw, reactive } from 'vue'
import type { Answer, Answers } from './manage'

export interface ConflictQuestion {
  /** What the answer is kept under: the caller's key for this conflict. */
  key: string
  /** What is shown. */
  name: string
  existing: 'file' | 'dir'
  incoming: 'file' | 'dir'
}

interface Asking {
  questions: ConflictQuestion[]
  answers: Answers
  resolve: (a: Answers | null) => void
  signal?: AbortSignal
  onAbort: () => void
}

export const conflictState = reactive({
  /** The set being asked; `null` while the dialog is closed. */
  current: null as Asking | null,
  /** Which of its questions is shown. */
  index: 0,
  /** Whether the next answer goes for every question left too. */
  applyAll: false,
})

const waiting: Asking[] = []

function next() {
  const a = waiting.shift() ?? null
  conflictState.current = a
  conflictState.index = 0
  conflictState.applyAll = false
}

function finish(a: Asking, result: Answers | null) {
  a.signal?.removeEventListener('abort', a.onAbort)
  if (conflictState.current === a) next()
  else if (waiting.includes(a)) waiting.splice(waiting.indexOf(a), 1)
  a.resolve(result)
}

/**
 * Asks about each of `questions` in turn; the answer of each by its `key`, or `null` when the
 * dialog was closed (all of it is called off then). `signal` aborting closes it with `null` too.
 */
export function askConflicts(
  questions: ConflictQuestion[],
  opts: { signal?: AbortSignal } = {},
): Promise<Answers | null> {
  const { signal } = opts
  if (signal?.aborted) return Promise.resolve(null)
  if (questions.length === 0) return Promise.resolve({})
  return new Promise((resolve) => {
    // Raw: `conflictState.current` must give back this very object to be told apart.
    const a: Asking = markRaw({
      questions,
      answers: {},
      resolve,
      signal,
      onAbort: () => finish(a, null),
    })
    signal?.addEventListener('abort', a.onAbort)
    waiting.push(a)
    if (conflictState.current === null) next()
  })
}

/** The question shown; `null` while none is. */
export function currentQuestion(): ConflictQuestion | null {
  const a = conflictState.current
  return a?.questions[conflictState.index] ?? null
}

/** How many questions come after the one shown. */
export function questionsLeft(): number {
  const a = conflictState.current
  return a ? a.questions.length - conflictState.index - 1 : 0
}

/** Answers the question shown (and every one left, when `applyAll` is on). */
export function answerConflict(answer: Answer): void {
  const a = conflictState.current
  if (!a) return
  const last = conflictState.applyAll ? a.questions.length : conflictState.index + 1
  for (let i = conflictState.index; i < last; i++) a.answers[a.questions[i]!.key] = answer
  if (last >= a.questions.length) finish(a, a.answers)
  else conflictState.index = last
}

/** Closes the dialog: the set shown is called off. */
export function closeConflicts(): void {
  const a = conflictState.current
  if (a) finish(a, null)
}

/** Calls off every set, shown or waiting; for tests and signing out. */
export function resetConflicts(): void {
  for (const a of [...waiting]) finish(a, null)
  closeConflicts()
}
