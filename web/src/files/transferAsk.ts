import { reactive } from 'vue'
import { baseName } from '../paths'

export type NoTrashAnswer = 'delete' | 'keep'

interface Asking {
  machine: string
  names: string[]
  resolve: (a: NoTrashAnswer | null) => void
}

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

export function answerNoTrash(answer: NoTrashAnswer | null): void {
  const a = current
  show(waiting.shift() ?? null)
  a?.resolve(answer)
}

export function closeNoTrash(): void {
  const all = [...(current ? [current] : []), ...waiting.splice(0)]
  show(null)
  for (const a of all) a.resolve(null)
}

export function askNoTrash(machineName: string, paths: string[]): Promise<NoTrashAnswer | null> {
  return new Promise((resolve) => {
    const a: Asking = { machine: machineName, names: paths.map(baseName), resolve }
    if (current === null) show(a)
    else waiting.push(a)
  })
}
