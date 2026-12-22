// The folders made root on purpose (PRD-43 I1), kept by each machine's core. The core alone decides
// what is kept, how many and in which order. Neither call throws, and nothing is shown when one
// fails (decision 28): the root changes all the same, and Places only leaves the group out.
import { type MachineId, request } from '../api'
import { timeoutOf } from './api'

const ROOTS = '/api/files/roots'

/** The records each machine has not answered yet. */
const unanswered = new Map<MachineId, Promise<unknown>>()

/** Call it without waiting for the folder to be read: the core keeps none it cannot read. */
export async function recordRoot(m: MachineId, path: string): Promise<void> {
  const sent = request('POST', ROOTS, { path }, timeoutOf(m), { machine: m, quiet: true }).catch(
    () => {
      // Decision 28: said nowhere and not sent again.
    },
  )
  const all = Promise.all([unanswered.get(m), sent])
  unanswered.set(m, all)
  await all
  if (unanswered.get(m) === all) unanswered.delete(m)
}

/**
 * The folders made root on machine `m`, the last one first; none when they cannot be read. Asked
 * for only once the records on their way are answered, so a folder just made root is there.
 */
export async function listRoots(m: MachineId): Promise<string[]> {
  await unanswered.get(m)
  try {
    const res = await request('GET', ROOTS, undefined, timeoutOf(m), { machine: m, quiet: true })
    const { folders } = (await res.json()) as { folders: { path: string }[] }
    return folders.map((f) => f.path)
  } catch {
    // Decision 28: Places leaves the group out.
    return []
  }
}
