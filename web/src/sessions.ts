// Hub's session lists and the registered agents, shared by the sidebar and the pages: one list
// per machine (PRD-33), this one's (`sessionsState`, `local`) and each other machine's
// (`sessionsOf`). A list is ordered by when each session was put on Hub's list, newest
// first: a session's id is a ULID, so comparing ids compares those times, and a session that
// changes keeps its place. The lists are loaded once signed in, each with the `seq` of the last
// event it includes; the core's events (`/api/events`, started once all are back) keep them up to
// date, so what any window does shows in every window. An event no newer than its machine's list
// is already in it and is dropped: each machine counts `seq` on its own, so a list is only ever
// compared with its own machine's events (ADR-33-2). A session's marks
// (`attention`, `pinnedAt`, `lastSentAt`) and its `folder` change only through `session.patch`:
// every other copy put in place of one on the list (`session.updated`, `replaceSession`,
// `replaceSessionFrom`, `addSession`) keeps the ones on the list, as it may be older than the
// last patch. Only the list as loaded, `session.added` and a session not on the list yet take
// them from the copy.
//
// The other machines are listed in `machinesState` (machines.ts), kept current by the `machine.*`
// events. A machine the core cannot reach, or whose Hub's API differs, has the list the core kept
// from when it last could (`offline`, `incompatible`); its `machine.resync` reads it again.
//
// Only the Hub that started a running session, or took it over last, can talk to it (PRD-57). A
// session's `owner` says who that is as its own machine sees it, so `'self'` on another machine is
// that machine's Hub: which of those are this one's is read apart (`owners`, `isOwn`).

import {
  getCurrentScope,
  onScopeDispose,
  reactive,
  readonly,
  ref,
  shallowRef,
  watch,
  type Ref,
} from 'vue'
import type { RouteLocationRaw } from 'vue-router'
import {
  checkForUpdate,
  getHubInfo,
  getLaunches,
  listAgents,
  listMachines,
  listSessions,
  markSeen,
  onStartedElsewhere,
  type Agent,
  type MachineId,
  type MachineList,
  type MachineView,
  type UpdateResult,
  type Session,
  type SessionFolder,
  type SessionList,
} from './api'
import { resetCommands } from './commands'
import { resetConversationCache } from './conversations'
import { clearAllDrafts } from './draft'
import { clearEditDrafts } from './files/edit/drafts'
import { resetWatches } from './files/watch'
import {
  onAgentEvent,
  onMachineEvent,
  onMachineResync,
  onResync,
  onSessionEvent,
  startEvents,
  stopEvents,
  type MachineCursor,
  type MachineEvent,
  type SessionEvent,
} from './events'
import { lockState } from './lock'
import { machineReady, machinesState, resetMachines, setUpdateInfo } from './machines'
import { sessionPath } from './paths'
import { clearPendingFiles } from './pendingFiles'
import { clearPendingPictures } from './pendingPictures'
import { clearPromptDrafts } from './promptDrafts'
import { clearRequestDrafts } from './requestDrafts'
import { resetResumes } from './resume'
import { session } from './session'
import { showToast } from './toast'
import { texts } from './texts'
import { loadQuotas, noteMachineStates, resetUsage } from './usage'
import { shownInParts } from './workspace/tabs'

/** One machine's list and agents. */
export interface SessionsState {
  /** Newest on Hub's list first (by id); `null` while loading. */
  sessions: Session[] | null
  /** The registered agents; `null` while not known yet (or, for another machine, unreadable). */
  agents: Agent[] | null
  /** Whether any agent is registered; `null` while not known yet. Set with `agents`. */
  hasAgents: boolean | null
  /** Another machine the core cannot reach: `sessions` is the list it kept. */
  offline: boolean
  /** Another machine whose Hub's API differs from this one's: `sessions` is the list kept. */
  incompatible: boolean
}

const blankState = (): SessionsState => ({
  sessions: null,
  agents: null,
  hasAgents: null,
  offline: false,
  incompatible: false,
})

/** This machine's list; the same object as `sessionsOf('local')`. */
export const sessionsState = reactive<SessionsState>(blankState())

// Every machine's list, by machine; reactive, so that one added later shows where it is read.
const lists = reactive(new Map<MachineId, SessionsState>([['local', sessionsState]]))
// What `sessionsOf` gives for a machine with no list (yet): never written.
const noList: SessionsState = readonly(reactive(blankState())) as SessionsState

/** What is kept about one machine's list besides what is shown. */
interface ListMeta {
  /** Bumped on every load, so an answer that arrives late is dropped. */
  generation: number
  /** The `seq` of the last event the list includes. */
  listSeq: number
  /** The run the list was read in: the first connection asks for its events. */
  listRun: string
  /** The `seq` of the last event that changed each session on the list. */
  changedAt: Map<string, number>
  /**
   * The list events received while the list is read again: those newer than the new list are
   * applied to it once it arrives, so none is lost.
   */
  whileLoading: SessionEvent[] | null
}

const metas = new Map<MachineId, ListMeta>()

function metaOf(m: MachineId): ListMeta {
  let meta = metas.get(m)
  if (!meta) {
    meta = { generation: 0, listSeq: 0, listRun: '', changedAt: new Map(), whileLoading: null }
    metas.set(m, meta)
  }
  return meta
}

/** Machine `m`'s list and agents; an empty one, never filled, for a machine not known. */
export function sessionsOf(m: MachineId): SessionsState {
  return lists.get(m) ?? noList
}

/** Machine `m`'s list to fill, made when there is none. */
function stateOf(m: MachineId): SessionsState {
  let st = lists.get(m)
  if (!st) {
    lists.set(m, blankState())
    st = lists.get(m)!
  }
  return st
}

// Bumped on every load and on sign-out, so an answer that arrives late is dropped.
let generation = 0
// Whether the events were started since signing in.
let eventsStarted = false
// Whether the machines' updates were read since signing in.
let updatesRead = false
/** The last update of this computer this browser was told of. */
const UPDATE_TOLD_KEY = 'alweice-hub-update-told'
// The `seq` of conversations read before the first connection (`registerTabSeq`), by machine.
const tabSeqs = new Map<MachineId, Map<string, number>>()

// The `owner` of the sessions on the other machines that are this Hub's; `null` until first read.
const owners = shallowRef<ReadonlySet<string> | null>(null)
// The reads of `owners`, counted as asked, and the last one that counts: older answers are dropped.
let ownersAsked = 0
let ownersTaken = 0

/**
 * Reads `owners` again; failing, those read before stay. Never rejects. Waited for before a session
 * this window just started is put on the list: with the owners from before, it would show as
 * another Hub's.
 */
export async function loadOwners(): Promise<void> {
  const mine = ++ownersAsked
  try {
    const read = await getLaunches()
    if (mine <= ownersTaken) return
    ownersTaken = mine
    owners.value = new Set(read)
  } catch {
    // The next `launches.changed` or `resync` reads them again.
  }
}

function forgetOwners() {
  ownersTaken = ownersAsked
  owners.value = null
}

/**
 * Whether the running session `s` of machine `m` is this Hub's to talk to; `null` while that is not
 * known yet. Reactive.
 */
export function isOwn(s: Session, m: MachineId): boolean | null {
  if (m === 'local') return s.owner === 'self'
  if (owners.value === null) return null
  return s.owner !== null && owners.value.has(s.owner)
}

function applyList(m: MachineId, list: SessionList) {
  const meta = metaOf(m)
  const st = stateOf(m)
  meta.listSeq = list.seq
  meta.listRun = list.run
  meta.changedAt.clear()
  st.sessions = sorted(list.sessions.map(filled))
  st.offline = list.offline === true
  st.incompatible = list.incompatible === true
  const missed = meta.whileLoading ?? []
  meta.whileLoading = null
  for (const e of missed) onListEvent(e)
}

/**
 * Reads machine `m`'s list and agents; resolves to whether the list was read. Another machine's
 * agents that cannot be read (it is offline or incompatible) are not known (`null`); this
 * machine's stay as they were, the API layer shows why.
 */
async function loadList(m: MachineId): Promise<boolean> {
  const meta = metaOf(m)
  const mine = ++meta.generation
  const st = stateOf(m)
  if (eventsStarted) meta.whileLoading = []
  // Dropped by a newer load of this machine, or by signing out (which forgets `meta`).
  const late = () => metas.get(m) !== meta || mine !== meta.generation
  let listed = false
  // Each is shown as soon as it arrives: "No agents registered yet." need not wait for the list.
  await Promise.all([
    listSessions(m).then(
      (list) => {
        if (late()) return
        applyList(m, list)
        listed = true
        // Not before: `launches.changed` comes only for what changed after the list was made.
        if (m === 'local') void loadOwners()
      },
      () => {
        if (!late()) meta.whileLoading = null
      },
    ),
    listAgents(m).then(
      (agents) => {
        if (late()) return
        st.agents = agents
        st.hasAgents = agents.length > 0
      },
      () => {
        if (late() || m === 'local') return
        st.agents = null
        st.hasAgents = null
      },
    ),
  ])
  return listed
}

/** Puts the machines as the core lists them in place: those gone lose their lists. */
function setMachines(machines: MachineView[]) {
  machinesState.list = machines
  machinesState.order = ['local', ...machines.map((x) => x.id)]
  machinesState.loaded = true
  const known = new Set(machinesState.order)
  for (const m of [...lists.keys()]) if (!known.has(m)) forgetMachine(m)
}

function forgetMachine(m: MachineId) {
  if (m === 'local') return
  lists.delete(m)
  metas.delete(m)
  tabSeqs.delete(m)
}

/**
 * Reads the machines, then each one's list and agents, and the quotas of each connected and
 * compatible one. Resolves once all are back, to the `seq` of each quota snapshot read.
 */
async function loadMachines(mine: number): Promise<Map<MachineId, number>> {
  const quotaSeqs = new Map<MachineId, number>()
  // Read with the machines, not only once: a core updated in place comes back with a resync.
  void getHubInfo().then(
    ({ version, os }) => {
      if (mine !== generation) return
      machinesState.localVersion = version
      machinesState.localOs = os ?? null
    },
    // Shown by the API layer; the version read before stays.
    () => {},
  )
  let list: MachineList
  try {
    list = await listMachines()
  } catch {
    // Shown by the API layer; the other machines stay as they were.
    return quotaSeqs
  }
  if (mine !== generation) return quotaSeqs
  const { machines } = list
  setMachines(machines)
  setUpdateInfo(list)
  noteMachineStates(true)
  // The page loaded again after this computer's Hub updated (PRD-35): once, when first read.
  // The core keeps that result until the next update, so this browser notes which one it told.
  if (!updatesRead) {
    updatesRead = true
    const update = list.local?.update
    if (update?.status === 'done') {
      const told = `${update.from ?? ''}>${update.to}`
      if (localStorage.getItem(UPDATE_TOLD_KEY) !== told) {
        localStorage.setItem(UPDATE_TOLD_KEY, told)
        showToast(texts.localUpdatedToast(update.to))
      }
    }
  }
  await Promise.all(
    machines.map(async ({ id }) => {
      const [, seq] = await Promise.all([loadList(id), machineReady(id) ? loadQuotas(id) : null])
      if (seq !== null) quotaSeqs.set(id, seq)
    }),
  )
  return quotaSeqs
}

/**
 * Loads every machine's list, whether there are agents and this machine's agents' quota; the
 * first time after signing in, once all are back, also starts the events. Failures are shown by
 * the API layer.
 */
export async function startSessions(): Promise<void> {
  const mine = ++generation
  const [listed, quotaSeqs, quotaSeq] = await Promise.all([
    loadList('local'),
    loadMachines(mine),
    loadQuotas(),
  ])
  if (eventsStarted || mine !== generation || !listed) return
  eventsStarted = true
  // The first connection starts early enough for the list, the quota and every conversation
  // already read; each drops the events it already includes. Without a quota snapshot, a
  // `resync` reads it again later. Each other machine starts from its own list and quota the same
  // way; one whose list could not be read (or is the one kept while offline) asks from nothing,
  // and gets its `machine.resync` once it can be read.
  const local = metaOf('local')
  const since = Math.min(
    local.listSeq,
    ...(quotaSeq === null ? [] : [quotaSeq]),
    ...(tabSeqs.get('local')?.values() ?? []),
  )
  const machines: Record<string, MachineCursor> = {}
  for (const { id } of machinesState.list) {
    const meta = metaOf(id)
    const quota = quotaSeqs.get(id)
    machines[id] = {
      run: meta.listRun,
      seq: Math.min(
        meta.listSeq,
        ...(quota === undefined ? [] : [quota]),
        ...(tabSeqs.get(id)?.values() ?? []),
      ),
    }
  }
  tabSeqs.clear()
  startEvents(since, local.listRun, machines)
}

/**
 * Loads the lists and whether there are agents again, e.g. after adding or removing an agent;
 * for another machine `m`, only its own (and which of its sessions are this Hub's).
 */
export async function reloadSessions(m: MachineId = 'local'): Promise<void> {
  if (m === 'local') return startSessions()
  if (lists.has(m)) await Promise.all([loadList(m), loadOwners()])
}

/**
 * The `seq` of a conversation of machine `m` read before the events first connected: the first
 * connection then starts from it when it is older than the list. Later connections go on from
 * the last event received, so it is ignored once connected.
 */
export function registerTabSeq(id: string, seq: number, m: MachineId = 'local'): void {
  if (eventsStarted) return
  let seqs = tabSeqs.get(m)
  if (!seqs) tabSeqs.set(m, (seqs = new Map()))
  const known = seqs.get(id)
  seqs.set(id, known === undefined ? seq : Math.min(known, seq))
}

/**
 * Forgets the lists, the machines, the events, the conversations, the resumes and the Hub's
 * command list kept, as on signing out.
 */
export function resetSessions(): void {
  generation++
  stopEvents()
  stopRefreshingUpdates()
  eventsStarted = false
  updatesRead = false
  metas.clear()
  tabSeqs.clear()
  for (const m of [...lists.keys()]) forgetMachine(m)
  Object.assign(sessionsState, blankState())
  forgetOwners()
  resetMachines()
  resetConversationCache()
  resetResumes()
  clearPendingPictures()
  clearPendingFiles()
  clearRequestDrafts()
  resetCommands()
  resetUsage()
  resetWatches()
}

function onListEvent(e: SessionEvent) {
  const st = lists.get(e.machine)
  if (!st || st.sessions === null) return
  const meta = metaOf(e.machine)
  // Kept before the seq is looked at: a list read again after its machine started again counts
  // from a smaller seq, and an event newer than it must not be lost.
  meta.whileLoading?.push(e)
  if (e.seq <= meta.listSeq) return
  if (['session.added', 'session.updated', 'session.state', 'session.patch'].includes(e.type)) {
    meta.changedAt.set(e.session, e.seq)
  }
  const m = e.machine
  switch (e.type) {
    case 'session.added':
      // Put on Hub's list (again): taken as sent, marks and folder included.
      putSession(filled(e.data as Session), m)
      break
    case 'session.removed':
      // Removed in another window (or this one): off the list.
      removeSessions([e.session], m)
      break
    case 'session.updated':
      replaceSession(filled(e.data as Session), m)
      break
    case 'session.patch': {
      const old = st.sessions.find((s) => s.id === e.session)
      if (old && typeof e.data === 'object' && e.data !== null) {
        putInPlace(patched(old, e.data), m)
      }
      break
    }
    case 'session.state': {
      const old = st.sessions.find((s) => s.id === e.session)
      if (old) {
        replaceSession(
          {
            ...old,
            state: e.data.state,
            turnRunning: e.data.turnRunning ?? false,
            background: e.data.background ?? [],
          },
          m,
        )
      }
      break
    }
  }
}

/** The fields of a machine a `machine.state` event carries. */
const MACHINE_STATE_KEYS = [
  'state',
  'reason',
  'actions',
  'warnings',
  'compatible',
  'remoteVersion',
  'remoteApi',
  'features',
  'heldBuild',
] as const

// The versions and updates are only in `GET /api/machines` (PRD-35 I4): read it again after a
// machine's state changed or an update ended, at most once a second, as events tend to come in
// bursts (a machine's state and its update's result, or every machine of a batch).
const REFRESH_UPDATES_MS = 1000
let refreshTimer: ReturnType<typeof setTimeout> | undefined

function refreshUpdatesSoon() {
  if (refreshTimer !== undefined) return
  const mine = generation
  refreshTimer = setTimeout(() => {
    refreshTimer = undefined
    void listMachines().then(
      (list) => {
        if (mine === generation) setUpdateInfo(list)
      },
      // Shown by the API layer; what was read before stays.
      () => {},
    )
  }, REFRESH_UPDATES_MS)
}

let checkingUpdates = false

/**
 * Has the core look for a new release now, not at its next regular check, then reads the versions
 * and updates again (PRD-61). Not while one is under way; a failure changes nothing.
 */
export async function checkUpdates(): Promise<void> {
  if (checkingUpdates) return
  checkingUpdates = true
  const mine = generation
  try {
    await checkForUpdate()
    if (mine === generation) refreshUpdatesSoon()
  } catch {
    // What was found before stays.
  } finally {
    checkingUpdates = false
  }
}

function stopRefreshingUpdates() {
  clearTimeout(refreshTimer)
  refreshTimer = undefined
  checkingUpdates = false
}

function onMachine(e: MachineEvent) {
  if (!eventsStarted) return
  switch (e.type) {
    case 'machine.state': {
      refreshUpdatesSoon()
      const old = machinesState.list.find((x) => x.id === e.id)
      if (!old || e.id === null) return
      const next: MachineView = { ...old }
      for (const key of MACHINE_STATE_KEYS) {
        if (key in e.data) (next as unknown as Record<string, unknown>)[key] = e.data[key]
      }
      machinesState.list = machinesState.list.map((x) => (x.id === e.id ? next : x))
      const st = stateOf(e.id)
      // Back online, the list kept stays until the `machine.resync` that follows reads it again.
      if (next.state === 'offline') st.offline = true
      else if (next.state === 'connected') st.offline = false
      st.incompatible = next.compatible === false
      noteMachineStates(false)
      return
    }
    case 'machine.added': {
      if (e.id === null || machinesState.list.some((x) => x.id === e.id)) return
      const added = e.id
      const mine = generation
      // The list has every field of the new machine; the event only its id and name.
      void listMachines().then(
        (list) => {
          if (mine !== generation || !list.machines.some((x) => x.id === added)) return
          setMachines(list.machines)
          setUpdateInfo(list)
          noteMachineStates(false)
          void loadList(added)
        },
        () => {},
      )
      return
    }
    case 'machine.renamed': {
      if (typeof e.data?.name !== 'string') return
      const name: string = e.data.name
      machinesState.list = machinesState.list.map((x) => (x.id === e.id ? { ...x, name } : x))
      return
    }
    case 'machine.removed': {
      if (e.id === null) return
      const gone = e.id
      machinesState.list = machinesState.list.filter((x) => x.id !== gone)
      machinesState.order = machinesState.order.filter((x) => x !== gone)
      forgetMachine(gone)
      return
    }
    case 'machine.add': {
      const job = e.data?.job
      if (typeof job !== 'string') return
      const { job: _job, ...rest } = e.data as { job: string } & Record<string, unknown>
      machinesState.jobs = { ...machinesState.jobs, [job]: rest as never }
      return
    }
    case 'machine.update': {
      if (e.id === null || typeof e.data?.status !== 'string') return
      const { id: _id, ...result } = e.data as { id: string } & Record<string, unknown>
      const update = result as unknown as UpdateResult
      if (e.id === 'local') {
        const local = machinesState.local
        if (local) machinesState.local = { ...local, update }
      } else {
        const known = machinesState.updates[e.id] ?? { hasUpdate: false, newerThanLocal: false }
        machinesState.updates = { ...machinesState.updates, [e.id]: { ...known, update } }
      }
      if (update.status !== 'running') refreshUpdatesSoon()
      return
    }
  }
}

onSessionEvent(onListEvent)
// What was missed cannot be given: read the lists again.
onResync(() => {
  if (eventsStarted) void startSessions()
})
onMachineEvent(onMachine)
// What was missed of one machine cannot be given: read its list and agents again.
onMachineResync((m) => {
  if (!eventsStarted || !machinesState.order.includes(m)) return
  void loadList(m)
})
// An agent was signed in to (PRD-45): its status and hint are on its conversations and agents.
onAgentEvent((e) => {
  if (e.type !== 'agent.account' || !eventsStarted) return
  if (lists.has(e.machine)) void loadList(e.machine)
})

onAgentEvent((e) => {
  // Another machine's own is about the machines that one manages.
  if (e.type === 'launches.changed' && e.machine === 'local' && eventsStarted) void loadOwners()
})
onStartedElsewhere((m) => {
  if (eventsStarted) void reloadSessions(m)
})

/**
 * Loads the list once signed in and unlocked (also when the core answers again after "Can't
 * reach") and forgets everything, events included, on signing out or locking; every
 * conversation's draft goes on signing out.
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
  // Not signed in (signed out, removed, or so when the page loaded): every draft goes (PRD-37
  // decision 40, PRD-40 decision 7).
  watch(
    () => session.phase === 'ready' && !session.signedIn,
    (signedOut) => {
      if (!signedOut) return
      clearAllDrafts()
      clearEditDrafts()
      clearPromptDrafts()
    },
    { immediate: true },
  )
}

/** Takes sessions off machine `m`'s list. */
export function removeSessions(ids: string[], m: MachineId = 'local'): void {
  const gone = new Set(ids)
  const st = lists.get(m)
  if (st?.sessions) st.sessions = st.sessions.filter((s) => !gone.has(s.id))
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
  owner: true,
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

/** Puts `s` as it is in place of the session with its id, if that is on machine `m`'s list. */
function putInPlace(s: Session, m: MachineId): void {
  const st = lists.get(m)
  const list = st?.sessions
  if (!st || !list || !list.some((o) => o.id === s.id)) return
  st.sessions = sorted(list.map((o) => (o.id === s.id ? s : o)))
}

/** Puts `s` on machine `m`'s list as it is, in place of the session with its id if there. */
function putSession(s: Session, m: MachineId): void {
  const st = lists.get(m)
  if (!st) return
  const list = (st.sessions ?? []).filter((o) => o.id !== s.id)
  st.sessions = sorted([...list, s])
}

/**
 * Puts a newer copy of a session in place of the old one; its place does not change, nor do its
 * marks and folder.
 */
export function replaceSession(s: Session, m: MachineId = 'local'): void {
  const old = lists.get(m)?.sessions?.find((o) => o.id === s.id)
  if (old) putInPlace(withMarksOf(s, old), m)
}

/**
 * Has the core resume session `id` or take it over (`ask`), then puts its answer in place of the old
 * copy once it is known to be this Hub's. An event that came meanwhile wins: the core sends one with
 * the new owner before it answers, and what came after that is newer than the answer. Rejects as
 * `ask` does.
 */
export async function replaceStarted(
  id: string,
  m: MachineId,
  ask: () => Promise<Session>,
): Promise<void> {
  const meta = metaOf(m)
  const newest = () => meta.changedAt.get(id) ?? meta.listSeq
  const before = newest()
  const s = await ask()
  await loadOwners()
  if (metas.get(m) === meta && newest() === before) replaceSession(s, m)
}

/**
 * Puts a copy of a session that was current at event `seq` in place of the old one, unless an
 * event after that changed it already: the newest copy wins.
 */
export function replaceSessionFrom(s: Session, seq: number, m: MachineId = 'local'): void {
  if (!lists.has(m)) return
  const meta = metaOf(m)
  if ((meta.changedAt.get(s.id) ?? meta.listSeq) > seq) return
  replaceSession(s, m)
}

/**
 * Adds a session that was just put on Hub's list. If it is there already (its `session.added`
 * came first), replaces it like `replaceSession`, keeping its marks and folder.
 */
export function addSession(s: Session, m: MachineId = 'local'): void {
  const old = lists.get(m)?.sessions?.find((o) => o.id === s.id)
  putSession(old ? withMarksOf(s, old) : filled(s), m)
}

/**
 * The kind of an agent registered on machine `m`, for its logo; `''` for an agent not (or no
 * longer) known.
 */
export function kindOf(agentId: string, m: MachineId = 'local'): string {
  return sessionsOf(m).agents?.find((a) => a.id === agentId)?.kind ?? ''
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

/** Where conversation `id` of machine `m` opens. */
export function sessionRoute(m: MachineId, id: string): RouteLocationRaw {
  return sessionPath(m, id)
}

type Shown = { machine: MachineId; id: string }

const shownRef = shallowRef<readonly Shown[]>([])
/**
 * The conversations shown while the page is in front and not locked, one of each part at most
 * (`shownInParts`), of whichever machine; none until `startSeenReporter` runs.
 */
export const shownSessions: Readonly<Ref<readonly Shown[]>> = shownRef

export function isShown(m: MachineId, id: string): boolean {
  return shownRef.value.some((s) => s.machine === m && s.id === id)
}

/**
 * A session's status: waiting for an answer; a result not seen yet (failed or done), unless its
 * conversation is `shown`, where it is seen right away; else ended, or working on a turn,
 * background work running between turns, idle. Without `shown`, `s` is one of this machine's and
 * whether it is shown now counts.
 */
export function statusOf(s: Session, shown: boolean = isShown('local', s.id)): SessionStatus {
  if (s.state === 'waiting') return 'waiting'
  if (!shown) {
    if (s.attention === 'failed') return 'failed'
    if (s.attention === 'done') return 'done'
  }
  if (s.state === 'ended') return 'ended'
  if (s.turnRunning) return 'working'
  return (s.background ?? []).length > 0 ? 'background' : 'idle'
}

/**
 * Keeps `shownSessions` to what the parts show while the page is in front, signed in and not
 * locked, and tells the core of each when it has a result not seen yet: once it is shown, or once
 * the result arrives meanwhile. Stops, and `shownSessions` goes back to none, when the effect scope
 * it was started in ends; main.ts starts it once.
 */
export function startSeenReporter(): void {
  const visible = ref(document.visibilityState === 'visible')
  const onVisibility = () => {
    visible.value = document.visibilityState === 'visible'
  }
  document.addEventListener('visibilitychange', onVisibility)
  const keyOf = (s: Shown) => `${s.machine}/${s.id}`
  const signedOut = () => session.phase === 'ready' && !session.signedIn
  // A locked page shows nothing, so nothing is seen.
  const inFront = () =>
    visible.value && !signedOut() && !lockState.locked ? shownInParts() : []
  watch(
    () => inFront().map(keyOf).join('\n'),
    () => {
      shownRef.value = inFront().map(({ machine, id }) => ({ machine, id }))
    },
    { immediate: true, flush: 'sync' },
  )
  // Each conversation is compared on its own, so the same one and attention never send twice.
  let before = new Map<string, Session['attention']>()
  watch(
    () =>
      shownRef.value.map((at) => {
        const listed = sessionsOf(at.machine).sessions?.find((s) => s.id === at.id)
        return { at, attention: listed?.attention ?? null }
      }),
    (now) => {
      for (const { at, attention } of now) {
        if (attention !== null && before.get(keyOf(at)) !== attention) {
          void markSeen(at.id, at.machine)
        }
      }
      before = new Map(now.map(({ at, attention }) => [keyOf(at), attention]))
    },
    { immediate: true },
  )
  if (getCurrentScope()) {
    onScopeDispose(() => {
      document.removeEventListener('visibilitychange', onVisibility)
      shownRef.value = []
    })
  }
}

/** The title shown for a session: its own, or "New conversation" while it has none. */
export function titleOf(s: Session): string {
  return s.title || texts.untitledConversation
}
