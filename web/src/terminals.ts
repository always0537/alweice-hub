import { reactive } from 'vue'
import { ApiError, changeTerminal, createTerminal, deleteTerminal, listTerminals } from './api'
import type { MachineId, Terminal } from './api'
import { clearDraft, draftsUnder } from './draft'
import { type AgentEvent, onAgentEvent } from './events'
import { machineOf } from './machines'
import { isOwn, loadOwners } from './sessions'
import type { Names } from './useRename'

export { openTerminal } from './workspace/tabs'

interface TerminalList {
  terminals: Terminal[] | null
  offline: boolean
}

interface Reading {
  missed: AgentEvent[]
}

const lists = reactive(new Map<MachineId, TerminalList>())
const readings = new Map<MachineId, Reading>()

const isSupported = (m: MachineId): boolean =>
  m === 'local' || (machineOf(m)?.features?.includes('terminals') ?? false)

function mayHaveTerminals(m: MachineId): boolean {
  const areFeaturesKnown = machineOf(m)?.state === 'connected'
  return isSupported(m) || !areFeaturesKnown
}

export function terminalsOf(m: MachineId): TerminalList & { supported: boolean } {
  const { terminals = null, offline = false } = lists.get(m) ?? {}
  return { terminals, offline, supported: isSupported(m) }
}

export function terminalOf(m: MachineId, id: string): Terminal | null {
  return lists.get(m)?.terminals?.find((t) => t.id === id) ?? null
}

export const knownTerminals = (m: MachineId): Terminal[] | null =>
  mayHaveTerminals(m) ? terminalsOf(m).terminals : []

export const terminalNames: Names = {
  now: (id, m) => terminalOf(m, id)?.name,
  save: async (id, name, m) => (await changeTerminal(m, id, { name })).name,
}

export function isTerminalGone(m: MachineId, id: string): boolean {
  return terminalsOf(m).terminals !== null && terminalOf(m, id) === null
}

const draftsOf = (m: MachineId) => `terminal:${m}/`

export const terminalDraftKey = (m: MachineId, id: string) => draftsOf(m) + id

function clearDraftsOfGone(m: MachineId, kept: Terminal[]): void {
  const keys = new Set(kept.map((t) => terminalDraftKey(m, t.id)))
  for (const key of draftsUnder(draftsOf(m))) if (!keys.has(key)) clearDraft(key)
}

export function isOwnTerminal(t: Terminal, m: MachineId): boolean | null {
  return isOwn(t, m)
}

export async function readTerminals(m: MachineId): Promise<void> {
  if (!mayHaveTerminals(m)) {
    forgetTerminals(m)
    return
  }
  const reading: Reading = { missed: [] }
  readings.set(m, reading)
  const isLate = () => readings.get(m) !== reading
  try {
    const { terminals, offline, incompatible } = await listTerminals(m)
    if (isLate()) return
    lists.set(m, { terminals, offline: offline === true })
    for (const e of reading.missed) apply(e)
    if (!offline && !incompatible) clearDraftsOfGone(m, lists.get(m)?.terminals ?? [])
  } catch {
  } finally {
    if (!isLate()) readings.delete(m)
  }
}

export function followMachine(m: MachineId, isOffline: boolean): void {
  const list = lists.get(m)
  if (list) list.offline = isOffline
  else if (isSupported(m) && !readings.has(m)) void readTerminals(m)
}

export function forgetTerminals(m: MachineId): void {
  lists.delete(m)
  readings.delete(m)
}

export function resetTerminals(): void {
  lists.clear()
  readings.clear()
}

function put(m: MachineId, terminal: Terminal): void {
  const list = lists.get(m)
  if (!list?.terminals) return
  const isListed = list.terminals.some((t) => t.id === terminal.id)
  list.terminals = isListed
    ? list.terminals.map((t) => (t.id === terminal.id ? terminal : t))
    : [...list.terminals, terminal]
}

function remove(m: MachineId, id: string): void {
  const list = lists.get(m)
  if (list?.terminals) list.terminals = list.terminals.filter((t) => t.id !== id)
  clearDraft(terminalDraftKey(m, id))
}

function patch(m: MachineId, { id, busy, folder, lastTypedAt }: Partial<Terminal>): void {
  const old = terminalOf(m, id ?? '')
  if (!old) return
  put(m, {
    ...old,
    busy: busy ?? old.busy,
    folder: folder ?? old.folder,
    lastTypedAt: lastTypedAt ?? old.lastTypedAt,
  })
}

function apply({ machine, type, data }: AgentEvent): void {
  if (type === 'terminal.added' || type === 'terminal.updated') put(machine, data)
  else if (type === 'terminal.removed') remove(machine, data.id)
  else if (type === 'terminal.patch') patch(machine, data)
}

onAgentEvent((e) => {
  readings.get(e.machine)?.missed.push(e)
  apply(e)
})

export async function startTerminal(m: MachineId, shell: string, cwd: string): Promise<Terminal> {
  const started = await createTerminal(m, shell, cwd)
  await loadOwners()
  if (!terminalOf(m, started.id)) put(m, started)
  return started
}

export async function replaceLaunched(
  m: MachineId,
  id: string,
  launch: () => Promise<Terminal>,
): Promise<void> {
  const before = terminalOf(m, id)
  const launched = await launch()
  await loadOwners()
  if (terminalOf(m, id) === before) put(m, launched)
}

export async function endTerminal(
  m: MachineId,
  id: string,
  force: boolean,
): Promise<{ busy: string[] } | 'ended'> {
  try {
    await deleteTerminal(m, id, force)
  } catch (e) {
    if (!(e instanceof ApiError)) throw e
    if (e.code === 'TERMINAL_BUSY') return { busy: e.programs ?? [] }
    if (e.code !== 'TERMINAL_NOT_FOUND') throw e
  }
  remove(m, id)
  return 'ended'
}
