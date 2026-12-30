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
  detail?: string
  next?: Notice | null
}

export interface Conditions {
  unsaved: boolean
  notKept: boolean
  noHub: boolean
  away: 'offline' | 'incompatible' | null
  deleted: boolean
  changed: boolean
  attempt: Notice | null
  failure: Notice | null
  unread: Notice | null
}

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
