// Paths on a machine, worked out in the browser without asking it. How they are spelled depends
// on the machine's OS: Windows takes `\` and `/` and ignores case; Linux takes only `/` and does
// not. When a machine's OS is not known yet, the rules that cannot be wrong for either are used.
import type { MachineId } from '../api'
import { machineOf, machinesState } from '../machines'

export type Os = 'linux' | 'windows' | null

/** Machine `m`'s OS; `null` while not known. */
export function osOf(m: MachineId): Os {
  if (m === 'local') return machinesState.localOs
  return machineOf(m)?.os ?? null
}

/** `X:\` or `X:/`, and `\\server\share\` or `//server/share/` (the separator after optional). */
const WINDOWS_ROOT = /^(?:[A-Za-z]:[\\/]|[\\/]{2}[^\\/]+[\\/][^\\/]+(?:[\\/]|$))/

/** The root `path` starts with (`''` for none) and the names after it. */
function split(os: Os, path: string): { root: string; names: string[] } {
  let root = ''
  if (os !== 'linux') root = WINDOWS_ROOT.exec(path)?.[0] ?? ''
  if (!root && os !== 'windows' && path.startsWith('/')) root = '/'
  const rest = path.slice(root.length)
  const names = rest.split(os === 'linux' ? '/' : /[\\/]/).filter((n) => n !== '')
  return { root, names }
}

/** The separator to join names with on `os`, for a path spelled like `like`. */
function separatorOf(os: Os, like: string): string {
  if (os === 'windows') return '\\'
  if (like.includes('/')) return '/'
  return like.includes('\\') ? '\\' : '/'
}

function join(os: Os, root: string, names: string[], sep: string): string {
  let start = root
  if (os === 'windows') start = root.replace(/\//g, '\\')
  if (start && !/[\\/]$/.test(start) && names.length > 0) start += sep
  return start + names.join(sep)
}

/**
 * What every spelling of the same path on machine `m` has in common, with the machine in it, so
 * paths of different machines never match.
 */
export function pathKey(m: MachineId, path: string): string {
  const os = osOf(m)
  let p = os === 'windows' ? path.replace(/\//g, '\\') : path
  const trailing = os === 'linux' ? /\/$/ : /[\\/]$/
  while (trailing.test(p) && split(os, p).names.length > 0) p = p.slice(0, -1)
  if (os === 'windows') p = p.toLowerCase()
  return `${m}\u0000${p}`
}

/** `rel` taken from folder `base` on machine `m`, with `.` and `..` worked out (never above the
 *  root); `rel` itself when it is absolute. */
export function joinPath(m: MachineId, base: string, rel: string): string {
  const os = osOf(m)
  if (split(os, rel).root) return rel
  const sep = separatorOf(os, base)
  const { root, names } = split(os, base)
  for (const name of split(os, rel).names) {
    if (name === '.') continue
    if (name === '..') names.pop()
    else names.push(name)
  }
  return join(os, root, names, sep)
}

/** The folder `path` is in on machine `m`; `null` for a root. */
export function parentOf(m: MachineId, path: string): string | null {
  const os = osOf(m)
  const { root, names } = split(os, path)
  if (names.length === 0 || (!root && names.length === 1)) return null
  return join(os, root, names.slice(0, -1), separatorOf(os, path))
}

/**
 * Where `path` on machine `m` is once `from` became `to` (renamed or moved): `to` for `from`
 * itself, the same names under `to` for a path inside it; `null` for a path neither.
 */
export function movedPath(m: MachineId, path: string, from: string, to: string): string | null {
  const target = pathKey(m, from)
  const names: string[] = []
  for (let p: string | null = path; p !== null; p = parentOf(m, p)) {
    if (pathKey(m, p) !== target) {
      names.push(baseName(m, p))
      continue
    }
    return names.length === 0 ? to : joinPath(m, to, names.reverse().join('/'))
  }
  return null
}

/** The last name in `path` on machine `m`; a root is its own. */
export function baseName(m: MachineId, path: string): string {
  const os = osOf(m)
  const { root, names } = split(os, path)
  return names.at(-1) ?? root
}
