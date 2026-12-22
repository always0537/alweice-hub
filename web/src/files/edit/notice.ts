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
  failure: Notice | null
}

/** The one notice to show. */
export function noticeOf(c: Conditions): Notice | null {
  return c.unsaved ? c.failure : null
}
