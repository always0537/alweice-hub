import { type ApiError, type MachineId, reasonOf, request, SLOW_TIMEOUT_MS } from './api'
import { machineOf } from './machines'
import { pluginsSupport, type PluginsSupport } from './plugins'
import { texts } from './texts'
import type { DiffGroup } from './workspace/tabs'

export interface GitRow {
  kind: 'gap' | 'ctx' | 'del' | 'add'
  text: string
  old?: number | null
  new?: number | null
}

export type ChangeStatus = 'modified' | 'added' | 'deleted' | 'renamed'

export interface Diff {
  rows: GitRow[]
  shown: 'text' | 'binary' | 'tooLarge' | 'noLines' | 'none'
  status: ChangeStatus | null
}

export interface ChangedFile {
  path: string
  from: string | null
  status: ChangeStatus
  added: number | null
  removed: number | null
}

export interface ListedFiles {
  files: ChangedFile[]
  more: number | null
}

export interface Changes {
  root: string
  branch: string | null
  head: string | null
  target: string | null
  ahead: number | null
  behind: number | null
  fetchProblem: string | null
  uncommitted: ListedFiles
  committed: ListedFiles | null
}

export const gitSupport = (m: MachineId): PluginsSupport => pluginsSupport(m, 'git-changes')

const nameOfMachine = (m: MachineId) => machineOf(m)?.name ?? m

export function gitBarred(m: MachineId): string | null {
  const support = gitSupport(m)
  if (support === 'ok') return null
  if (support === 'offline') return texts.filesOffline(nameOfMachine(m))
  if (support === 'incompatible') return texts.machineIncompatibleComposer
  return texts.gitOutdated(nameOfMachine(m), machineOf(m)?.remoteVersion ?? texts.versionUnknown)
}

export function gitProblem(m: MachineId, e: ApiError): string {
  switch (e.code) {
    case 'FOLDER_NOT_FOLLOWED':
      return texts.folderNotFollowed
    case 'FOLDER_NOT_FOUND':
      return texts.folderNotFound
    case 'GIT_UNREADABLE':
      return texts.cantReadGitWhy(e.message)
    case 'MACHINE_OFFLINE':
    case 'MACHINE_UNREACHABLE':
      return texts.filesOffline(nameOfMachine(m))
    case 'MACHINE_INCOMPATIBLE':
      return texts.machineIncompatibleComposer
    default:
      return reasonOf(e)
  }
}

const FETCH_TIMEOUT_MS = 90_000

const quietly = (machine: MachineId) => ({ machine, quiet: true, apiErrors: true })

export async function readChanges(m: MachineId, folder: string): Promise<Changes> {
  const path = `/api/git/changes?folder=${encodeURIComponent(folder)}`
  const res = await request('GET', path, undefined, SLOW_TIMEOUT_MS, quietly(m))
  return (await res.json()) as Changes
}

export async function fetchRemote(m: MachineId, folder: string): Promise<void> {
  await request('POST', '/api/git/fetch', { folder }, FETCH_TIMEOUT_MS, quietly(m))
}

export async function readDiff(
  m: MachineId,
  at: { root: string; group: DiffGroup; path: string; from: string | null },
): Promise<Diff> {
  const { root, group, path, from } = at
  const asked = Object.entries({ root, group, path, from: from ?? '' })
    .map(([name, value]) => `${name}=${encodeURIComponent(value)}`)
    .join('&')
  const res = await request('GET', `/api/git/diff?${asked}`, undefined, SLOW_TIMEOUT_MS, quietly(m))
  return (await res.json()) as Diff
}
