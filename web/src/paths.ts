// Where a conversation of any machine opens, and the tag of its notification: shared by the page
// and the service worker (PRD-34), so both build them the same way. Also how a folder's path splits
// into its name and the folder it is in (the sidebar, the recent folders of PRD-36). The worker is
// built on its own with as little as it needs, so this file imports types only, nothing that runs.
import type { MachineId } from './api'

/** The address of conversation `id` of machine `m`; both parts are encoded. */
export function sessionPath(m: MachineId, id: string): string {
  const path = `/sessions/${encodeURIComponent(id)}`
  return m === 'local' ? path : `/m/${encodeURIComponent(m)}${path}`
}

/**
 * The tag of the notification of conversation `id` of machine `m`: one notification per
 * conversation on a device. Not an address, so nothing is encoded.
 */
export function noticeTag(m: MachineId, id: string): string {
  return m === 'local' ? `session-${id}` : `session-${m}:${id}`
}

/**
 * The last part of a path, `/` and `\` both separating. The sidebar's name of a folder: a root
 * keeps no separator (`C:\` gives `C:`, `/` stays `/`).
 */
export function baseName(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? path
}

/** The name of the folder a path is in, for the sidebar; `null` when there is none. */
export function parentName(path: string): string | null {
  const parts = path.split(/[\\/]/).filter(Boolean)
  return parts.length >= 2 ? parts[parts.length - 2]! : null
}

/** `/`, a drive (`C:\`, `C:/`) or a share (`\\server\share`, a separator after it allowed). */
function isRoot(path: string): boolean {
  return (
    path === '/' || /^[A-Za-z]:[\\/]$/.test(path) || /^\\\\[^\\/]+[\\/][^\\/]+[\\/]?$/.test(path)
  )
}

/**
 * A folder's name (its last part) and the path of the folder it is in, written with the
 * separators of `path`. A root is all name, with no parent; a parent that is a root keeps its
 * separator (`C:\a` is `a` in `C:\`). A separator at the end counts for nothing.
 */
export function splitFolder(path: string): { name: string; parent: string } {
  // A root first: taking its separator off would turn `C:\` into `C:`.
  if (isRoot(path)) return { name: path, parent: '' }
  const trimmed = path.replace(/[\\/]+$/, '')
  const cut = Math.max(trimmed.lastIndexOf('/'), trimmed.lastIndexOf('\\'))
  if (trimmed === '' || cut < 0) return { name: trimmed || path, parent: '' }
  const name = trimmed.slice(cut + 1)
  const parent = trimmed.slice(0, cut)
  const withSeparator = trimmed.slice(0, cut + 1)
  return { name, parent: !isRoot(parent) && isRoot(withSeparator) ? withSeparator : parent }
}
