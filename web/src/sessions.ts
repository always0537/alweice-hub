// Hub's session list and the registered agents, shared by the sidebar and the pages. The list is ordered by when each session was put on Hub's list, newest
// first: a session's id is a ULID, so comparing ids compares those times, and a session that
// changes keeps its place. The list is loaded once signed in, with the `seq` of the last event it includes; the core's events
// (`/api/events`, started right after) keep it up to date, so what any window does shows in every
// window. An event no newer than the list is already in it and is dropped. A session's marks
// (`attention`, `pinnedAt`, `lastSentAt`) and its `folder` change only through `session.patch`:
// every other copy put in place of one on the list (`session.updated`, `replaceSession`,
// `replaceSessionFrom`, `addSession`) keeps the ones on the list, as it may be older than the
// last patch. Only the list as loaded, `session.added` and a session not on the list yet take
// them from the copy.

import { getCurrentScope, onScopeDispose, reactive, readonly, ref, watch, type Ref } from 'vue'
import type { Router } from 'vue-router'
import {
  listAgents,
  listSessions,
  markSeen,
  type Agent,
  type Session,
  type SessionFolder,
  type SessionList,
} from './api'
import { resetCommands } from './commands'
import { resetConversationCache } from './conversations'
import { clearDraft } from './draft'
import { onResync, onSessionEvent, startEvents, stopEvents, type SessionEvent } from './events'
import { lockState } from './lock'
import { session } from './session'
import { texts } from './texts'
import { loadQuotas, resetUsage } from './usage'

export const sessionsState = reactive({
  /** Newest on Hub's list first (by id); `null` while loading. */
  sessions: null as Session[] | null,
  /** The registered agents; `null` while not known yet. */
  agents: null as Agent[] | null,
  /** Whether any agent is registered; `null` while not known yet. Set with `agents`. */
  hasAgents: null as boolean | null,
})

// Bumped on every load and on sign-out, so an answer that arrives late is dropped.
let generation = 0
// The `seq` of the last event the list includes.
let listSeq = 0
// The run the list was read in: the first connection asks for its events.
let listRun = ''
// Whether the events were started since signing in.
let eventsStarted = false
// The `seq` of conversations read before the first connection (`registerTabSeq`).
const tabSeqs = new Map<string, number>()
// The `seq` of the last event that changed each session on the list.
const changedAt = new Map<string, number>()
// The list events received while the list is read again: those newer than the new list are
// applied to it once it arrives, so none is lost.
let whileLoading: SessionEvent[] | null = null

function applyList(list: SessionList) {
  listSeq = list.seq
  listRun = list.run
  changedAt.clear()
  sessionsState.sessions = sorted(list.sessions.map(filled))
  const missed = whileLoading ?? []
  whileLoading = null
  for (const e of missed) onListEvent(e)
}

/**
 * Loads the list, whether there are agents and the agents' quota; the first time after signing
 * in, once all are back, also starts the events. Failures are shown by the API layer.
 */
export async function startSessions(): Promise<void> {
  const mine = ++generation
  if (eventsStarted) whileLoading = []
  let listed = false
  // Each is shown as soon as it arrives: "No agents registered yet." need not wait for the list.
  const [, , quotaSeq] = await Promise.all([
    listSessions().then(
      (list) => {
        if (mine !== generation) return
        applyList(list)
        listed = true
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
    loadQuotas(),
  ])
  if (eventsStarted || mine !== generation || !listed) return
  eventsStarted = true
  // The first connection starts early enough for the list, the quota and every conversation
  // already read; each drops the events it already includes. Without a quota snapshot, a
  // `resync` reads it again later.
  const since = Math.min(listSeq, ...(quotaSeq === null ? [] : [quotaSeq]), ...tabSeqs.values())
  tabSeqs.clear()
  startEvents(since, listRun)
}

/** Loads the list and whether there are agents again, e.g. after adding or removing an agent. */
export function reloadSessions(): Promise<void> {
  return startSessions()
}

/**
 * The `seq` of a conversation read before the events first connected: the first connection
 * then starts from it when it is older than the list. Later connections go on from the last
 * event received, so it is ignored once connected.
 */
export function registerTabSeq(id: string, seq: number): void {
  if (eventsStarted) return
  const known = tabSeqs.get(id)
  tabSeqs.set(id, known === undefined ? seq : Math.min(known, seq))
}

/**
 * Forgets the lists, the events, the conversations and the Hub's command list kept, as on signing
 * out.
 */
export function resetSessions(): void {
  generation++
  stopEvents()
  eventsStarted = false
  listSeq = 0
  listRun = ''
  whileLoading = null
  tabSeqs.clear()
  changedAt.clear()
  sessionsState.sessions = null
  sessionsState.agents = null
  sessionsState.hasAgents = null
  resetConversationCache()
  resetCommands()
  resetUsage()
}

function onListEvent(e: SessionEvent) {
  if (e.machine !== 'local') return
  if (sessionsState.sessions === null || e.seq <= listSeq) return
  whileLoading?.push(e)
  if (['session.added', 'session.updated', 'session.state', 'session.patch'].includes(e.type)) {
    changedAt.set(e.session, e.seq)
  }
  switch (e.type) {
    case 'session.added':
      // Put on Hub's list (again): taken as sent, marks and folder included.
      putSession(filled(e.data as Session))
      break
    case 'session.removed':
      // Removed in another window (or this one): off the list.
      removeSessions([e.session])
      break
    case 'session.updated':
      replaceSession(filled(e.data as Session))
      break
    case 'session.patch': {
      const old = sessionsState.sessions.find((s) => s.id === e.session)
      if (old && typeof e.data === 'object' && e.data !== null) {
        putInPlace(patched(old, e.data))
      }
      break
    }
    case 'session.state': {
      const old = sessionsState.sessions.find((s) => s.id === e.session)
      if (old) {
        replaceSession({
          ...old,
          state: e.data.state,
          turnRunning: e.data.turnRunning ?? false,
          background: e.data.background ?? [],
        })
      }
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
 * Loads the list once signed in and unlocked (also when the core answers again after "Can't
 * reach") and forgets everything, events included, on signing out or locking; the draft kept
 * across a lock goes on signing out.
 */
export function watchSignIn(): void {
  watch(
    () => session.signedIn && session.phase === 'ready' && !lockState.locked,
    (ready) => {
      if (ready) startSessions()
      else if (!session.signedIn || lockState.locked) resetSessions()
    },
    { immediate: true },
  )
  // Not signed in (signed out, removed, or so when the page loaded): no draft is kept (PRD-27).
  watch(
    () => session.phase === 'ready' && !session.signedIn,
    (signedOut) => {
      if (signedOut) clearDraft()
    },
    { immediate: true },
  )
}

/** Takes sessions off the list. */
export function removeSessions(ids: string[]): void {
  const gone = new Set(ids)
  if (sessionsState.sessions) {
    sessionsState.sessions = sessionsState.sessions.filter((s) => !gone.has(s.id))
  }
}

/**
 * A session as the core sent it, with what an older core leaves out filled in: `turnRunning` as
 * `false`, the background work as none, the marks as `null`, the folder as one not known yet.
 */
function filled(s: Session): Session {
  return {
    ...s,
    turnRunning: typeof s.turnRunning === 'boolean' ? s.turnRunning : false,
    background: Array.isArray(s.background) ? s.background : [],
    attention: s.attention ?? null,
    pinnedAt: s.pinnedAt ?? null,
    lastSentAt: s.lastSentAt ?? null,
    folder: s.folder ?? unknownFolder(s.cwd),
  }
}

/** The folder of a session whose core did not say what git sees there. */
function unknownFolder(cwd: string): SessionFolder {
  return {
    key: cwd,
    kind: 'unknown',
    repo: null,
    subpath: null,
    branch: null,
    head: null,
    gitError: null,
    missing: false,
  }
}

// The fields a `session.patch` may write: every field of a session but its id. An object, so
// that a field added to `Session` must be added here too.
const PATCHABLE: Record<Exclude<keyof Session, 'id'>, true> = {
  agentId: true,
  agentName: true,
  kindName: true,
  agentSessionId: true,
  cwd: true,
  title: true,
  updatedAt: true,
  state: true,
  turnRunning: true,
  background: true,
  exitReason: true,
  resumable: true,
  agentStatus: true,
  agentHint: true,
  attention: true,
  pinnedAt: true,
  lastSentAt: true,
  folder: true,
}
const PATCH_KEYS = Object.keys(PATCHABLE) as (keyof Session)[]

/**
 * A session with the fields a `session.patch` carries written in. A field it carries is written
 * also when it is `null` (`{"attention": null}` means seen); one it leaves out stays as it was,
 * and keys that are not a session's fields are ignored.
 */
function patched(old: Session, data: Record<string, unknown>): Session {
  const next: Record<string, unknown> = { ...old }
  for (const key of PATCH_KEYS) if (key in data) next[key] = data[key]
  return next as unknown as Session
}

/** Newest on Hub's list first: ids are ULIDs, so the larger id was added later. */
function sorted(list: Session[]): Session[] {
  return [...list].sort((a, b) => (a.id < b.id ? 1 : a.id > b.id ? -1 : 0))
}

/**
 * `s` with the marks and the folder of `old`: those change only through `session.patch`, so a
 * copy from anywhere else never replaces them.
 */
function withMarksOf(s: Session, old: Session): Session {
  return {
    ...s,
    attention: old.attention,
    pinnedAt: old.pinnedAt,
    lastSentAt: old.lastSentAt,
    folder: old.folder,
  }
}

/** Puts `s` as it is in place of the session with its id, if that is on the list. */
function putInPlace(s: Session): void {
  const list = sessionsState.sessions
  if (!list || !list.some((o) => o.id === s.id)) return
  sessionsState.sessions = sorted(list.map((o) => (o.id === s.id ? s : o)))
}

/** Puts `s` on the list as it is, in place of the session with its id if that is there. */
function putSession(s: Session): void {
  const list = (sessionsState.sessions ?? []).filter((o) => o.id !== s.id)
  sessionsState.sessions = sorted([...list, s])
}

/**
 * Puts a newer copy of a session in place of the old one; its place does not change, nor do its
 * marks and folder.
 */
export function replaceSession(s: Session): void {
  const old = sessionsState.sessions?.find((o) => o.id === s.id)
  if (old) putInPlace(withMarksOf(s, old))
}

/**
 * Puts a copy of a session that was current at event `seq` in place of the old one, unless an
 * event after that changed it already: the newest copy wins.
 */
export function replaceSessionFrom(s: Session, seq: number): void {
  if ((changedAt.get(s.id) ?? listSeq) > seq) return
  replaceSession(s)
}

/**
 * Adds a session that was just put on Hub's list. If it is there already (its `session.added`
 * came first), replaces it like `replaceSession`, keeping its marks and folder.
 */
export function addSession(s: Session): void {
  const old = sessionsState.sessions?.find((o) => o.id === s.id)
  putSession(old ? withMarksOf(s, old) : filled(s))
}

/** The kind of a registered agent, for its logo; `''` for an agent not (or no longer) known. */
export function kindOf(agentId: string): string {
  return sessionsState.agents?.find((a) => a.id === agentId)?.kind ?? ''
}

/** What a session's status mark shows. */
export type SessionStatus =
  | 'waiting'
  | 'failed'
  | 'done'
  | 'working'
  | 'background'
  | 'idle'
  | 'ended'

/** Every status, the one that most needs you first. */
export const STATUS_ORDER: readonly SessionStatus[] = [
  'waiting',
  'failed',
  'done',
  'working',
  'background',
  'idle',
  'ended',
]

const open = ref<string | null>(null)
/**
 * The session whose conversation is open while the tab is in front; `null` when there is none,
 * and until `startSeenReporter` runs.
 */
export const openId: Readonly<Ref<string | null>> = readonly(open)

/**
 * A session's status: waiting for an answer; a result not seen yet (failed or done), unless its
 * conversation is the one `open`, where it is seen right away; else ended, or working on a turn,
 * background work running between turns, idle. `open` is the open conversation now unless
 * given.
 */
export function statusOf(s: Session, open: string | null = openId.value): SessionStatus {
  if (s.state === 'waiting') return 'waiting'
  if (s.id !== open) {
    if (s.attention === 'failed') return 'failed'
    if (s.attention === 'done') return 'done'
  }
  if (s.state === 'ended') return 'ended'
  if (s.turnRunning) return 'working'
  return (s.background ?? []).length > 0 ? 'background' : 'idle'
}

/**
 * Keeps `openId` to the conversation the address opens while the tab is in front and not locked,
 * and tells the core when that conversation has a result not seen yet: once it opens, or once the
 * result arrives while it is open. Stops, and `openId` goes back to `null`, when the effect scope it was
 * started in ends; main.ts starts it once, after making the router.
 */
export function startSeenReporter(router: Router): void {
  const shown = ref(document.visibilityState === 'visible')
  const onVisibility = () => {
    shown.value = document.visibilityState === 'visible'
  }
  document.addEventListener('visibilitychange', onVisibility)
  watch(
    () => {
      const route = router.currentRoute.value
      // A locked page shows nothing, so nothing is seen.
      return shown.value && !lockState.locked && route.path.startsWith('/sessions/')
        ? String(route.params.id)
        : null
    },
    (id) => {
      open.value = id
    },
    { immediate: true, flush: 'sync' },
  )
  // Each part is compared on its own, so the same id and attention never send twice.
  watch(
    [
      () => open.value,
      () => sessionsState.sessions?.find((s) => s.id === open.value)?.attention ?? null,
    ],
    ([id, attention]) => {
      if (id !== null && attention !== null) void markSeen(id)
    },
    { immediate: true },
  )
  if (getCurrentScope()) {
    onScopeDispose(() => {
      document.removeEventListener('visibilitychange', onVisibility)
      open.value = null
    })
  }
}

/** The title shown for a session: its own, or "New conversation" while it has none. */
export function titleOf(s: Session): string {
  return s.title || texts.untitledConversation
}
