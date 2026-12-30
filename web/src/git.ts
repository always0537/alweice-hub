import { type MachineId, request, SLOW_TIMEOUT_MS } from './api'
import { pluginsSupport, type PluginsSupport } from './plugins'
import type { DiffGroup } from './workspace/tabs'

export interface GitRow {
  kind: 'gap' | 'ctx' | 'del' | 'add'
  text: string
  old?: number | null
  new?: number | null
}

export interface Diff {
  rows: GitRow[]
  shown: 'text' | 'binary' | 'tooLarge' | 'noLines' | 'none'
  status: 'modified' | 'added' | 'deleted' | 'renamed' | null
}

export const gitSupport = (m: MachineId): PluginsSupport => pluginsSupport(m, 'git-changes')

export async function readDiff(
  m: MachineId,
  at: { root: string; group: DiffGroup; path: string; from: string | null },
): Promise<Diff> {
  const asked = Object.entries({ ...at, from: at.from ?? '' })
    .map(([name, value]) => `${name}=${encodeURIComponent(value)}`)
    .join('&')
  const opts = { machine: m, quiet: true, apiErrors: true }
  const res = await request('GET', `/api/git/diff?${asked}`, undefined, SLOW_TIMEOUT_MS, opts)
  return (await res.json()) as Diff
}
