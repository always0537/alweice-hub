// What an edited file says is wrong (PRD-40 decision 31).

export interface Notice {
  kind:
    | 'cannot-keep'
    | 'no-hub'
    | 'offline'
    | 'incompatible'
    | 'deleted'
    | 'changed'
    | 'unencodable'
    | 'failed'
  /** `unencodable`: the character; `failed`: the error code. */
  detail?: string
  next?: Notice | null
}

export interface Conditions {
  unsaved: boolean
  /** The browser cannot keep the unsaved words. */
  notKept: boolean
  noHub: boolean
  away: 'offline' | 'incompatible' | null
  deleted: boolean
  changed: boolean
  /** Why what the user chose about a file deleted or changed could not be written. */
  attempt: Notice | null
  /** Why saving by itself failed. */
  failure: Notice | null
  /** Why the file, not what it was any more, cannot be read. */
  unread: Notice | null
}

/**
 * The one notice to show: what must be settled first. That the browser cannot keep the words
 * comes on top of another one only: alone, they are about to be saved.
 */
export function noticeOf(c: Conditions): Notice | null {
  const notice = mainNotice(c)
  return c.unsaved && c.notKept && notice ? { kind: 'cannot-keep', next: notice } : notice
}

function mainNotice(c: Conditions): Notice | null {
  if (c.noHub) return { kind: 'no-hub' }
  if (!c.unsaved) return null
  if (c.away) return { kind: c.away }
  if (c.deleted || c.changed) {
    const kind = c.deleted ? 'deleted' : 'changed'
    return c.attempt ? { kind, next: c.attempt } : { kind }
  }
  return c.failure?.kind === 'unencodable' ? c.failure : (c.unread ?? c.failure)
}
