// Hub's session list and the open tabs, shared by the sidebar, the tab bar and the pages. Only
// this window's own actions change it (from their HTTP answers); another window sees them after
// a reload.

import { reactive, watch } from 'vue'
import { listAgents, listSessions, type Session } from './api'
import { session } from './session'

export const sessionsState = reactive({
  /** Newest change first; `null` while loading. */
  sessions: null as Session[] | null,
  /** Whether any agent is registered; `null` while not known yet. */
  hasAgents: null as boolean | null,
  /** The open tabs (session ids), in the order they were opened. Kept in memory only. */
  tabs: [] as string[],
})

// Bumped on every load and on sign-out, so an answer that arrives late is dropped.
let generation = 0

/** Loads the list and whether there are agents. Failures are shown by the API layer. */
export async function startSessions(): Promise<void> {
  const mine = ++generation
  // Each is shown as soon as it arrives: "Register an agent first." need not wait for the list.
  await Promise.all([
    listSessions().then(
      (list) => {
        if (mine === generation) sessionsState.sessions = list.sessions
      },
      () => {},
    ),
    listAgents().then(
      (agents) => {
        if (mine === generation) sessionsState.hasAgents = agents.length > 0
      },
      () => {},
    ),
  ])
}

/** Loads the list and whether there are agents again, e.g. after adding or removing an agent. */
export function reloadSessions(): Promise<void> {
  return startSessions()
}

function clear() {
  generation++
  sessionsState.sessions = null
  sessionsState.hasAgents = null
  sessionsState.tabs = []
}

/**
 * Loads the list once signed in (also when the core answers again after "Can't reach") and
 * forgets everything on signing out.
 */
export function watchSignIn(): void {
  watch(
    () => session.signedIn && session.phase === 'ready',
    (ready) => {
      if (ready) startSessions()
      else if (!session.signedIn) clear()
    },
    { immediate: true },
  )
}

/** Opens a tab for the session, unless one is open already. */
export function openTab(id: string): void {
  if (!sessionsState.tabs.includes(id)) sessionsState.tabs.push(id)
}

/** Closes the session's tab; the session stays on the list. */
export function closeTab(id: string): void {
  sessionsState.tabs = sessionsState.tabs.filter((t) => t !== id)
}

/** Takes sessions off the list and closes their tabs. */
export function removeSessions(ids: string[]): void {
  const gone = new Set(ids)
  if (sessionsState.sessions) {
    sessionsState.sessions = sessionsState.sessions.filter((s) => !gone.has(s.id))
  }
  sessionsState.tabs = sessionsState.tabs.filter((t) => !gone.has(t))
}

function sorted(list: Session[]): Session[] {
  return [...list].sort((a, b) => b.updatedAt - a.updatedAt)
}

/** Puts a newer copy of a session in place of the old one and sorts again. */
export function replaceSession(s: Session): void {
  const list = sessionsState.sessions
  if (!list || !list.some((o) => o.id === s.id)) return
  sessionsState.sessions = sorted(list.map((o) => (o.id === s.id ? s : o)))
}

/** Adds a session that was just put on Hub's list (or replaces it, if already there). */
export function addSession(s: Session): void {
  const list = (sessionsState.sessions ?? []).filter((o) => o.id !== s.id)
  sessionsState.sessions = sorted([...list, s])
}
