import { markRaw, reactive } from 'vue'
import type { Answer, Answers } from './manage'

export interface ConflictQuestion {
  key: string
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
  current: null as Asking | null,
  index: 0,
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

export function askConflicts(
  questions: ConflictQuestion[],
  opts: { signal?: AbortSignal } = {},
): Promise<Answers | null> {
  const { signal } = opts
  if (signal?.aborted) return Promise.resolve(null)
  if (questions.length === 0) return Promise.resolve({})
  return new Promise((resolve) => {
    // Raw: read back from the reactive state, it would be a proxy and not this very object.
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

export function currentQuestion(): ConflictQuestion | null {
  const a = conflictState.current
  return a?.questions[conflictState.index] ?? null
}

export function questionsLeft(): number {
  const a = conflictState.current
  return a ? a.questions.length - conflictState.index - 1 : 0
}

export function answerConflict(answer: Answer): void {
  const a = conflictState.current
  if (!a) return
  const last = conflictState.applyAll ? a.questions.length : conflictState.index + 1
  for (let i = conflictState.index; i < last; i++) a.answers[a.questions[i]!.key] = answer
  if (last >= a.questions.length) finish(a, a.answers)
  else conflictState.index = last
}

export function closeConflicts(): void {
  const a = conflictState.current
  if (a) finish(a, null)
}

export function resetConflicts(): void {
  for (const a of [...waiting]) finish(a, null)
  closeConflicts()
}
