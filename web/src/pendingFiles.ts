// The files added to a conversation's message and not sent yet (PRD-70), by conversation
// (`<machine>/<id>`) and only in this page's memory, as the pictures (`pendingPictures.ts`). They are
// on the conversation's machine: the message only names them.
import { reactive } from 'vue'
import type { MachineId } from './api'
import { pathKey } from './files/path'

const pending = reactive(new Map<string, string[]>())

/** The full paths of those of `conversation`, in the order they were added. */
export const pendingFiles = (conversation: string): readonly string[] =>
  pending.get(conversation) ?? []

/** Adds those of `paths` that `conversation`, on machine `m`, does not have yet. */
export function addFiles(conversation: string, m: MachineId, paths: readonly string[]): void {
  const list = [...pendingFiles(conversation)]
  const keys = new Set(list.map((path) => pathKey(m, path)))
  for (const path of paths) {
    const key = pathKey(m, path)
    if (!keys.has(key)) list.push(path)
    keys.add(key)
  }
  if (list.length > 0) pending.set(conversation, list)
}

/** Takes `paths` off `conversation`: sent, or not wanted. */
export function removeFiles(conversation: string, paths: readonly string[]): void {
  const left = pendingFiles(conversation).filter((path) => !paths.includes(path))
  if (left.length > 0) pending.set(conversation, left)
  else pending.delete(conversation)
}

/** Those of `from` become those of `to`, on the same machine. */
export function moveFiles(from: string, to: string): void {
  const list = pending.get(from)
  if (!list) return
  pending.set(to, list)
  pending.delete(from)
}

export function clearPendingFiles(): void {
  pending.clear()
}
