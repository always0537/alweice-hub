// Where a conversation of any machine opens, and the tag of its notification: shared by the page
// and the service worker (PRD-34), so both build them the same way. The worker is built on its own
// with as little as it needs, so this file imports types only, nothing that runs.
import type { MachineId } from './api'

/** The address of conversation `id` of machine `m`; both parts are encoded. */
export function sessionPath(m: MachineId, id: string): string {
  const path = `/sessions/${encodeURIComponent(id)}`
  return m === 'local' ? path : `/m/${encodeURIComponent(m)}${path}`
}

/**
 * The tag of the notification of conversation `id` of machine `m`: one notification per
 * conversation on a device. Not an address, so nothing is encoded.
 */
export function noticeTag(m: MachineId, id: string): string {
  return m === 'local' ? `session-${id}` : `session-${m}:${id}`
}
