// The conversation on the address, read the same way by the app, the sidebar and the usage panel.
// A conversation of this machine is on `/sessions/<id>`, one of another machine (PRD-33) on
// `/m/<machine>/sessions/<id>`.
import type { MachineId } from './api'

type RouteLike = { path: string; params: Record<string, unknown> }

/** Whether the address is a conversation's, of any machine. */
export function onConversation(route: { path: string }): boolean {
  return route.path.startsWith('/sessions/') || /^\/m\/[^/]+\/sessions\//.test(route.path)
}

/** The conversation on the address: its id, of whichever machine; otherwise null. */
export function selectedSessionId(route: RouteLike): string | null {
  return onConversation(route) ? String(route.params.id) : null
}

/** The machine of the conversation on the address; `local` when there is none. */
export function selectedMachine(route: RouteLike): MachineId {
  return route.path.startsWith('/m/') && typeof route.params.machine === 'string'
    ? route.params.machine
    : 'local'
}
