/** The localStorage key: `{"<machine>/<id>": "text", ...}`. */
export const DRAFT_STORAGE_KEY = 'alweice-draft-v2'
/** The sessionStorage key used before: `{"session": "<id>", "text": "..."}`. */
export const OLD_DRAFT_KEY = 'alweice-draft'
export const DRAFT_SAVE_MS = 300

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
  }
}

function removeOld(): void {
  try {
    sessionStorage.removeItem(OLD_DRAFT_KEY)
  } catch {
  }
}

// An old draft names another machine's conversation `<machine>/<id>`, this computer's by id alone.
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

export function loadDraft(key: string): string | null {
  moveOld()
  return readDrafts().get(key) ?? null
}

export function draftsUnder(prefix: string): string[] {
  return [...readDrafts().keys()].filter((key) => key.startsWith(prefix))
}

export function withoutSent(sent: string, now: string): string {
  return now.startsWith(sent) ? now.slice(sent.length).trimStart() : now
}

export function clearDraft(key: string): void {
  moveOld()
  const drafts = readDrafts()
  if (!drafts.delete(key)) return
  writeDrafts(drafts)
}

const typing = new Set<() => void>()

export function onDraftsNeeded(flush: () => void): () => void {
  typing.add(flush)
  return () => typing.delete(flush)
}

export function moveDraft(from: string, to: string): void {
  for (const flush of [...typing]) flush()
  const text = loadDraft(from)
  if (text === null) return
  saveDraft(to, text)
  clearDraft(from)
}

export function clearAllDrafts(): void {
  try {
    localStorage.removeItem(DRAFT_STORAGE_KEY)
  } catch {
  }
  removeOld()
}
