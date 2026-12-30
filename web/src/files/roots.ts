import { type MachineId, request } from '../api'
import { timeoutOf } from './api'

const ROOTS = '/api/files/roots'

const unanswered = new Map<MachineId, Promise<unknown>>()

export async function recordRoot(m: MachineId, path: string): Promise<void> {
  const sent = request('POST', ROOTS, { path }, timeoutOf(m), { machine: m, quiet: true }).catch(
    () => {
    },
  )
  const all = Promise.all([unanswered.get(m), sent])
  unanswered.set(m, all)
  await all
  if (unanswered.get(m) === all) unanswered.delete(m)
}

export async function listRoots(m: MachineId): Promise<string[]> {
  await unanswered.get(m)
  try {
    const res = await request('GET', ROOTS, undefined, timeoutOf(m), { machine: m, quiet: true })
    const { folders } = (await res.json()) as { folders: { path: string }[] }
    return folders.map((f) => f.path)
  } catch {
    return []
  }
}
