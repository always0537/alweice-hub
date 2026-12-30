// What is typed in a conversation and not sent yet (PRD-37 decision 39): one draft per
// conversation, kept in this browser's localStorage as it is typed, so it outlives switching to
// another conversation, closing the tab, reloading and the next day. A conversation is named by
// `<machine>/<id>` (`local/<id>` on this computer). Sending forgets that conversation's draft;
// signing out forgets them all (decision 40). The single draft PRD-27 kept in sessionStorage
// across a lock is moved in the first time any of these is called.
//
// Storage is read on every call, never cached here: two Hub windows share the same localStorage.

/** The localStorage key: `{"<machine>/<id>": "text", ...}`. */
export const DRAFT_STORAGE_KEY = 'alweice-draft-v2'
/** The sessionStorage key PRD-27 used: `{"session": "<id>", "text": "..."}`. */
export const OLD_DRAFT_KEY = 'alweice-draft'
/** How long typing must pause before what is typed is kept, in milliseconds. */
export const DRAFT_SAVE_MS = 300

// A Map, not a plain object: a key is never mistaken for something an object inherits.
function readDrafts(): Map<string, string> {
  const drafts = new Map<string, string>()
  let parsed: unknown
  try {
    const raw = localStorage.getItem(DRAFT_STORAGE_KEY)
    if (raw === null) return drafts
    parsed = JSON.parse(raw)
  } catch {
    return drafts
  }
  if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) return drafts
  for (const [key, text] of Object.entries(parsed)) {
    if (typeof text === 'string') drafts.set(key, text)
  }
  return drafts
}

function writeDrafts(drafts: Map<string, string>): void {
  try {
    if (drafts.size === 0) localStorage.removeItem(DRAFT_STORAGE_KEY)
    else localStorage.setItem(DRAFT_STORAGE_KEY, JSON.stringify(Object.fromEntries(drafts)))
  } catch {
    // No storage (full or refused): the text is not kept, as before PRD-27.
  }
}

function removeOld(): void {
  try {
    sessionStorage.removeItem(OLD_DRAFT_KEY)
  } catch {
    // Nothing to remove.
  }
}

// The old draft is never written after PRD-37, so one already kept in the new format is newer and
// stays. PRD-33 kept another machine's draft under `<machine>/<id>` and this computer's under the
// id alone.
function moveOld(): void {
  let raw: string | null
  try {
    raw = sessionStorage.getItem(OLD_DRAFT_KEY)
  } catch {
    return
  }
  if (raw === null) return
  let old: unknown = null
  try {
    old = JSON.parse(raw)
  } catch {
    // Not JSON: nothing to move.
  }
  if (typeof old === 'object' && old !== null) {
    const { session, text } = old as { session?: unknown; text?: unknown }
    const usable =
      typeof session === 'string' &&
      session !== '' &&
      typeof text === 'string' &&
      text.trim() !== ''
    if (usable) {
      const key = session.includes('/') ? session : `local/${session}`
      const drafts = readDrafts()
      if (!drafts.has(key)) {
        drafts.set(key, text)
        writeDrafts(drafts)
      }
    }
  }
  removeOld()
}

/** Keeps `text` as the draft of `key`; text that is empty or only spaces forgets it. */
export function saveDraft(key: string, text: string): void {
  if (text.trim() === '') {
    clearDraft(key)
    return
  }
  moveOld()
  const drafts = readDrafts()
  drafts.set(key, text)
  writeDrafts(drafts)
}

/** The draft of `key`, left in storage; `null` when there is none. */
export function loadDraft(key: string): string | null {
  moveOld()
  return readDrafts().get(key) ?? null
}

export function withoutSent(sent: string, now: string): string {
  return now.startsWith(sent) ? now.slice(sent.length).trimStart() : now
}

/** Forgets the draft of `key`. */
export function clearDraft(key: string): void {
  moveOld()
  const drafts = readDrafts()
  if (!drafts.delete(key)) return
  writeDrafts(drafts)
}

// The fields that hold text not kept yet (DRAFT_SAVE_MS).
const typing = new Set<() => void>()

/** `flush` keeps what is typed in a field; called when all of it is needed. Returns how to stop. */
export function onDraftsNeeded(flush: () => void): () => void {
  typing.add(flush)
  return () => typing.delete(flush)
}

/** The draft of `from`, with what was typed just now, becomes that of `to`. */
export function moveDraft(from: string, to: string): void {
  for (const flush of [...typing]) flush()
  const text = loadDraft(from)
  if (text === null) return
  saveDraft(to, text)
  clearDraft(from)
}

/** Forgets every draft, the old one included. */
export function clearAllDrafts(): void {
  try {
    localStorage.removeItem(DRAFT_STORAGE_KEY)
  } catch {
    // Nothing to remove.
  }
  removeOld()
}
