// Hub's session list, the registered agents and the open tabs, shared by the sidebar, the tab
// bar and the pages. The list is ordered by when each session was put on Hub's list, newest
// first: a session's id is a ULID, so comparing ids compares those times, and a session that
// changes keeps its place. The list is loaded once signed in, with the `seq` of the last event it includes; the core's events
// (`/api/events`, started right after) keep it up to date, so what any window does shows in every
// window. An event no newer than the list is already in it and is dropped.

import { reactive, watch } from 'vue'
import { listAgents, listSessions, type Agent, type Session, type SessionList } from './api'
import { onResync, onSessionEvent, startEvents, stopEvents, type SessionEvent } from './events'
import { session } from './session'
import { texts } from './texts'

export const sessionsState = reactive({
  /** Newest on Hub's list first (by id); `null` while loading. */
  sessions: null as Session[] | null,
  /** The registered agents; `null` while not known yet. */
  agents: null as Agent[] | null,
  /** Whether any agent is registered; `null` while not known yet. Set with `agents`. */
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
  sessionsState.sessions = sorted(list.sessions.map(filled))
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
        if (mine !== generation) return
        sessionsState.agents = agents
        sessionsState.hasAgents = agents.length > 0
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
  sessionsState.agents = null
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
      addSession(filled(e.data as Session))
      break
    case 'session.removed':
      // Removed in another window (or this one): off the list, and its tab closes.
      removeSessions([e.session])
      break
    case 'session.updated':
      replaceSession(filled(e.data as Session))
      break
    case 'session.state': {
      const old = sessionsState.sessions.find((s) => s.id === e.session)
      if (old) replaceSession({ ...old, state: e.data.state, turnRunning: e.data.turnRunning ?? false })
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

/** A session as the core sent it, with `turnRunning` taken as `false` when an older core left it out. */
function filled(s: Session): Session {
  return typeof s.turnRunning === 'boolean' ? s : { ...s, turnRunning: false }
}

/** Newest on Hub's list first: ids are ULIDs, so the larger id was added later. */
function sorted(list: Session[]): Session[] {
  return [...list].sort((a, b) => (a.id < b.id ? 1 : a.id > b.id ? -1 : 0))
}

/** Puts a newer copy of a session in place of the old one; its place does not change. */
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

/** The kind of a registered agent, for its logo; `''` for an agent not (or no longer) known. */
export function kindOf(agentId: string): string {
  return sessionsState.agents?.find((a) => a.id === agentId)?.kind ?? ''
}

/** What a session's status mark shows. */
export type SessionStatus = 'working' | 'idle' | 'waiting' | 'ended'

/** A session's status: waiting for an answer, working on a turn, idle between turns, or ended. */
export function statusOf(s: Session): SessionStatus {
  if (s.state === 'ended') return 'ended'
  if (s.state === 'waiting') return 'waiting'
  return s.turnRunning ? 'working' : 'idle'
}

/** The title shown for a session: its own, or "New conversation" while it has none. */
export function titleOf(s: Session): string {
  return s.title || texts.untitledConversation
}
