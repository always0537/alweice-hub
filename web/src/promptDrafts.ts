// System prompts changed and not saved yet (PRD-65): one for each agent, kept in this browser's
// localStorage with every key pressed, as a phone may drop the page at any time. Locking keeps
// them; signing out forgets them all.
//
// Storage is read on every call, never cached here: two Hub windows share the same localStorage.
import type { MachineId } from './api'

export interface PromptDraft {
  /** As shown: without the file's BOM, and with `\n` for every line ending. */
  text: string
  /** The hash of the file it was made of; `null` when there was none. */
  base: string | null
}

/** The localStorage key: `{"<machine>/<agent id>": {"text": "…", "base": "<hash>" | null}, …}`. */
export const PROMPT_DRAFTS_KEY = 'alweice-prompt-drafts'

/** What storage did not take: kept for as long as the page is; `null` for one forgotten. */
const unstored = new Map<string, PromptDraft | null>()
let cleared = 0

const keyOf = (m: MachineId, id: string) => `${m}/${id}`

const isDraft = (value: unknown): value is PromptDraft => {
  if (typeof value !== 'object' || value === null) return false
  const { text, base } = value as { text?: unknown; base?: unknown }
  return typeof text === 'string' && (base === null || typeof base === 'string')
}

function readStored(): Map<string, PromptDraft> {
  const drafts = new Map<string, PromptDraft>()
  let parsed: unknown
  try {
    parsed = JSON.parse(localStorage.getItem(PROMPT_DRAFTS_KEY) ?? 'null')
  } catch {
    return drafts
  }
  if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) return drafts
  for (const [key, draft] of Object.entries(parsed)) {
    if (isDraft(draft)) drafts.set(key, { text: draft.text, base: draft.base })
  }
  return drafts
}

function put(key: string, draft: PromptDraft | null): void {
  const drafts = readStored()
  if (draft) drafts.set(key, draft)
  else if (!drafts.delete(key)) {
    unstored.delete(key)
    return
  }
  try {
    if (drafts.size === 0) localStorage.removeItem(PROMPT_DRAFTS_KEY)
    else localStorage.setItem(PROMPT_DRAFTS_KEY, JSON.stringify(Object.fromEntries(drafts)))
    unstored.delete(key)
  } catch {
    // Full or refused.
    unstored.set(key, draft)
  }
}

function readAll(): Map<string, PromptDraft> {
  const drafts = readStored()
  for (const [key, draft] of unstored) {
    if (draft) drafts.set(key, draft)
    else drafts.delete(key)
  }
  return drafts
}

/** The drafts of machine `m`, by agent id. */
export function promptDraftsOf(m: MachineId): Map<string, PromptDraft> {
  const prefix = keyOf(m, '')
  return new Map(
    [...readAll()]
      .filter(([key]) => key.startsWith(prefix))
      .map(([key, draft]) => [key.slice(prefix.length), draft]),
  )
}

export function savePromptDraft(m: MachineId, id: string, draft: PromptDraft): void {
  put(keyOf(m, id), { text: draft.text, base: draft.base })
}

export function forgetPromptDraft(m: MachineId, id: string): void {
  put(keyOf(m, id), null)
}

/** Forgets the drafts of machine `m`'s agents that are not among `ids`. */
export function keepPromptDrafts(m: MachineId, ids: readonly string[]): void {
  for (const id of promptDraftsOf(m).keys()) if (!ids.includes(id)) forgetPromptDraft(m, id)
}

/** Forgets the drafts of the other machines that are not among `machines`. */
export function keepPromptMachines(machines: readonly MachineId[]): void {
  for (const key of readAll().keys()) {
    const m = key.slice(0, key.indexOf('/'))
    if (m !== 'local' && !machines.includes(m)) put(key, null)
  }
}

/** On signing out; those storage refused go too. */
export function clearPromptDrafts(): void {
  cleared++
  unstored.clear()
  try {
    localStorage.removeItem(PROMPT_DRAFTS_KEY)
  } catch {
    // Nothing to remove.
  }
}

/**
 * How often they were all forgotten: what still goes on when the user signs out must not keep a
 * draft after it.
 */
export const promptDraftsCleared = () => cleared
