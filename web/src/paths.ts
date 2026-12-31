import type { MachineId } from './api'

export function sessionPath(m: MachineId, id: string): string {
  const path = `/sessions/${encodeURIComponent(id)}`
  return m === 'local' ? path : `/m/${encodeURIComponent(m)}${path}`
}

export function terminalPath(m: MachineId, id: string): string {
  const path = `/terminals/${encodeURIComponent(id)}`
  return m === 'local' ? path : `/m/${encodeURIComponent(m)}${path}`
}

export function noticeTag(m: MachineId, id: string): string {
  return m === 'local' ? `session-${id}` : `session-${m}:${id}`
}

export function baseName(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? path
}

export function parentName(path: string): string | null {
  const parts = path.split(/[\\/]/).filter(Boolean)
  return parts.length >= 2 ? parts[parts.length - 2]! : null
}

function isRoot(path: string): boolean {
  return (
    path === '/' || /^[A-Za-z]:[\\/]$/.test(path) || /^\\\\[^\\/]+[\\/][^\\/]+[\\/]?$/.test(path)
  )
}

export function splitFolder(path: string): { name: string; parent: string } {
  if (isRoot(path)) return { name: path, parent: '' }
  const trimmed = path.replace(/[\\/]+$/, '')
  const cut = Math.max(trimmed.lastIndexOf('/'), trimmed.lastIndexOf('\\'))
  if (trimmed === '' || cut < 0) return { name: trimmed || path, parent: '' }
  const name = trimmed.slice(cut + 1)
  const parent = trimmed.slice(0, cut)
  const withSeparator = trimmed.slice(0, cut + 1)
  return { name, parent: !isRoot(parent) && isRoot(withSeparator) ? withSeparator : parent }
}
