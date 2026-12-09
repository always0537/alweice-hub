// Hub's session list and the open tabs, shared by the sidebar, the tab bar and the pages. The
// list is loaded once signed in, with the `seq` of the last event it includes; the core's events
// (`/api/events`, started right after) keep it up to date, so what any window does shows in every
// window. An event no newer than the list is already in it and is dropped.

import { reactive, watch } from 'vue'
import { listAgents, listSessions, type Session, type SessionList } from './api'
import { onResync, onSessionEvent, startEvents, stopEvents, type SessionEvent } from './events'
import { session } from './session'

export const sessionsState = reactive({
  /** Running sessions first, then newest change first; `null` while loading. */
  sessions: null as Session[] | null,
  /** Whether any agent is registered; `null` while not known yet. */
  hasAgents: null as boolean | null,
  /** The open tabs (session ids), in the order they were opened. Kept in memory only. */
  tabs: [] as string[],
})

// Bumped on every load and on sign-out, so an answer that arrives late is dropped.
let generation = 0
// The `seq` of the last event the list includes.
let listSeq = 0
// Whether the events were started since signing in.
let eventsStarted = false
// The `seq` of tabs' contents read before the first connection (`registerTabSeq`).
const tabSeqs = new Map<string, number>()
// The `seq` of the last event that changed each session on the list.
const changedAt = new Map<string, number>()
// The list events received while the list is read again: those newer than the new list are
// applied to it once it arrives, so none is lost.
let whileLoading: SessionEvent[] | null = null

function applyList(list: SessionList) {
  listSeq = list.seq
  changedAt.clear()
  sessionsState.sessions = sorted(list.sessions)
  const missed = whileLoading ?? []
  whileLoading = null
  for (const e of missed) onListEvent(e)
  if (eventsStarted) return
  eventsStarted = true
  // The first connection starts early enough for every tab already read.
  const since = Math.min(list.seq, ...tabSeqs.values())
  tabSeqs.clear()
  startEvents(since, list.run)
}

/**
 * Loads the list and whether there are agents; the first time after signing in, also starts the
 * events. Failures are shown by the API layer.
 */
export async function startSessions(): Promise<void> {
  const mine = ++generation
  if (eventsStarted) whileLoading = []
  // Each is shown as soon as it arrives: "Register an agent first." need not wait for the list.
  await Promise.all([
    listSessions().then(
      (list) => {
        if (mine === generation) applyList(list)
      },
      () => {
        if (mine === generation) whileLoading = null
      },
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

/**
 * The `seq` of a tab's content read before the events first connected: the first connection
 * then starts from it when it is older than the list. Later connections go on from the last
 * event received, so it is ignored once connected.
 */
export function registerTabSeq(id: string, seq: number): void {
  if (eventsStarted) return
  const known = tabSeqs.get(id)
  tabSeqs.set(id, known === undefined ? seq : Math.min(known, seq))
}

/** Forgets the list, the tabs and the events, as on signing out. */
export function resetSessions(): void {
  generation++
  stopEvents()
  eventsStarted = false
  listSeq = 0
  whileLoading = null
  tabSeqs.clear()
  changedAt.clear()
  sessionsState.sessions = null
  sessionsState.hasAgents = null
  sessionsState.tabs = []
}

function onListEvent(e: SessionEvent) {
  if (sessionsState.sessions === null || e.seq <= listSeq) return
  whileLoading?.push(e)
  if (['session.added', 'session.updated', 'session.state'].includes(e.type)) {
    changedAt.set(e.session, e.seq)
  }
  switch (e.type) {
    case 'session.added':
      addSession(e.data as Session)
      break
    case 'session.removed':
      // Removed in another window (or this one): off the list, and its tab closes.
      removeSessions([e.session])
      break
    case 'session.updated':
      replaceSession(e.data as Session)
      break
    case 'session.state': {
      const old = sessionsState.sessions.find((s) => s.id === e.session)
      if (old) replaceSession({ ...old, state: e.data.state })
      break
    }
  }
}

onSessionEvent(onListEvent)
// What was missed cannot be given: read the list again.
onResync(() => {
  if (eventsStarted) void startSessions()
})

/**
 * Loads the list once signed in (also when the core answers again after "Can't reach") and
 * forgets everything, events included, on signing out.
 */
export function watchSignIn(): void {
  watch(
    () => session.signedIn && session.phase === 'ready',
    (ready) => {
      if (ready) startSessions()
      else if (!session.signedIn) resetSessions()
    },
    { immediate: true },
  )
}

/** Opens a tab for the session, unless one is open already. */
export function openTab(id: string): void {
  if (!sessionsState.tabs.includes(id)) sessionsState.tabs.push(id)
}

/** Closes the session's tab; the session stays on the list (and keeps running). */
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

const live = (s: Session) => s.state !== 'ended'

/** Running (and waiting) sessions first, then each part newest change first. */
function sorted(list: Session[]): Session[] {
  return [...list].sort(
    (a, b) => Number(live(b)) - Number(live(a)) || b.updatedAt - a.updatedAt,
  )
}

/** Puts a newer copy of a session in place of the old one and sorts again. */
export function replaceSession(s: Session): void {
  const list = sessionsState.sessions
  if (!list || !list.some((o) => o.id === s.id)) return
  sessionsState.sessions = sorted(list.map((o) => (o.id === s.id ? s : o)))
}

/**
 * Puts a copy of a session that was current at event `seq` in place of the old one, unless an
 * event after that changed it already: the newest copy wins.
 */
export function replaceSessionFrom(s: Session, seq: number): void {
  if ((changedAt.get(s.id) ?? listSeq) > seq) return
  replaceSession(s)
}

/** Adds a session that was just put on Hub's list (or replaces it, if already there). */
export function addSession(s: Session): void {
  const list = (sessionsState.sessions ?? []).filter((o) => o.id !== s.id)
  sessionsState.sessions = sorted([...list, s])
}
