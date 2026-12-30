import { reactive } from 'vue'
import type { MachineId } from './api'
import { pathKey } from './files/path'

const pending = reactive(new Map<string, string[]>())

export const pendingFiles = (conversation: string): readonly string[] =>
  pending.get(conversation) ?? []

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

export function removeFiles(conversation: string, paths: readonly string[]): void {
  const left = pendingFiles(conversation).filter((path) => !paths.includes(path))
  if (left.length > 0) pending.set(conversation, left)
  else pending.delete(conversation)
}

export function moveFiles(from: string, to: string): void {
  const list = pending.get(from)
  if (!list) return
  pending.set(to, list)
  pending.delete(from)
}

export function clearPendingFiles(): void {
  pending.clear()
}
