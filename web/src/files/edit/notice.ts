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
  deleted: boolean
  changed: boolean
  /** Why what the user chose about a file deleted or changed could not be written. */
  attempt: Notice | null
  /** Why saving by itself failed. */
  failure: Notice | null
}

/** The one notice to show: what must be settled first. */
export function noticeOf(c: Conditions): Notice | null {
  if (!c.unsaved) return null
  if (c.deleted || c.changed) {
    const kind = c.deleted ? 'deleted' : 'changed'
    return c.attempt ? { kind, next: c.attempt } : { kind }
  }
  return c.failure
}
