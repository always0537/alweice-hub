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
import { tellUpdatedOnLoad } from './localUpdate'
import { lockState } from './lock'
import { machineOf, machineReady, machinesState, resetMachines, setUpdateInfo } from './machines'
import { sessionPath } from './paths'
import { clearPendingFiles } from './pendingFiles'
import { clearPendingPictures } from './pendingPictures'
import { clearPromptDrafts } from './promptDrafts'
import { clearRequestDrafts } from './requestDrafts'
import { resetResumes } from './resume'
import { session } from './session'
import { resetTeamTasks } from './teamTasks'
import { followMachine, forgetTerminals, readTerminals, resetTerminals } from './terminals'
import { texts } from './texts'
import { isUnderway, machineInstalling } from './update'
import { loadQuotas, noteMachineStates, resetUsage } from './usage'
import { shownInParts } from './workspace/tabs'

export interface SessionsState {
  sessions: Session[] | null
  agents: Agent[] | null
  hasAgents: boolean | null
  offline: boolean
  incompatible: boolean
}

const blankState = (): SessionsState => ({
  sessions: null,
  agents: null,
  hasAgents: null,
  offline: false,
  incompatible: false,
})

export const sessionsState = reactive<SessionsState>(blankState())

const lists = reactive(new Map<MachineId, SessionsState>([['local', sessionsState]]))
const noList: SessionsState = readonly(reactive(blankState())) as SessionsState

interface ListMeta {
  generation: number
  listSeq: number
  listRun: string
  changedAt: Map<string, number>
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

export function sessionsOf(m: MachineId): SessionsState {
  return lists.get(m) ?? noList
}

export type MachineBlock = 'updating' | 'offline' | 'incompatible'

export function machineBlock(m: MachineId): MachineBlock | null {
  if (m === 'local') return null
  if (machineInstalling(machinesState, m)) return 'updating'
  const { offline, incompatible } = sessionsOf(m)
  if (offline) return 'offline'
  return incompatible || machineOf(m)?.compatible === false ? 'incompatible' : null
}

export interface PlacedSession {
  machine: MachineId
  session: Session
}

export const areAllListed = (): boolean =>
  machinesState.loaded && machinesState.order.every((m) => sessionsOf(m).sessions !== null)

export function workersOf(lead: string): PlacedSession[] {
  return [...lists].flatMap(([machine, { sessions }]) =>
    (sessions ?? [])
      .filter((s) => s.lead?.session === lead)
      .map((session) => ({ machine, session })),
  )
}

export function findSession(id: string): PlacedSession | null {
  for (const [machine, { sessions }] of lists) {
    const session = sessions?.find((s) => s.id === id)
    if (session) return { machine, session }
  }
  return null
}

function stateOf(m: MachineId): SessionsState {
  let st = lists.get(m)
  if (!st) {
    lists.set(m, blankState())
    st = lists.get(m)!
  }
  return st
}

let generation = 0
let eventsStarted = false
let updatesRead = false
const tabSeqs = new Map<MachineId, Map<string, number>>()

const owners = shallowRef<ReadonlySet<string> | null>(null)
let ownersAsked = 0
let ownersTaken = 0

export async function loadOwners(): Promise<void> {
  const mine = ++ownersAsked
  try {
    const read = await getLaunches()
    if (mine <= ownersTaken) return
    ownersTaken = mine
    owners.value = new Set(read)
  } catch {
  }
}

function forgetOwners() {
  ownersTaken = ownersAsked
  owners.value = null
}

export function isOwn(s: Pick<Session, 'owner'>, m: MachineId): boolean | null {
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

async function loadList(m: MachineId): Promise<boolean> {
  const meta = metaOf(m)
  const mine = ++meta.generation
  const st = stateOf(m)
  if (eventsStarted) meta.whileLoading = []
  const late = () => metas.get(m) !== meta || mine !== meta.generation
  let listed = false
  await Promise.all([
    listSessions(m).then(
      (list) => {
        if (late()) return
        applyList(m, list)
        listed = true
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

async function loadMachine(m: MachineId): Promise<boolean> {
  const listed = await loadList(m)
  if (listed) void readTerminals(m)
  return listed
}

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
  forgetTerminals(m)
}

async function loadMachines(mine: number): Promise<Map<MachineId, number>> {
  const quotaSeqs = new Map<MachineId, number>()
  void getHubInfo().then(
    ({ version, os, features, hubId }) => {
      if (mine !== generation) return
      machinesState.localVersion = version
      machinesState.localOs = os ?? null
      machinesState.localFeatures = features ?? []
      machinesState.hubId = hubId ?? null
    },
    () => {},
  )
  let list: MachineList
  try {
    list = await listMachines()
  } catch {
    return quotaSeqs
  }
  if (mine !== generation) return quotaSeqs
  const { machines } = list
  setMachines(machines)
  setUpdateInfo(list)
  noteMachineStates(true)
  if (!updatesRead) {
    updatesRead = true
    tellUpdatedOnLoad(list.local?.update ?? null)
  }
  await Promise.all(
    machines.map(async ({ id }) => {
      const [, seq] = await Promise.all([loadMachine(id), machineReady(id) ? loadQuotas(id) : null])
      if (seq !== null) quotaSeqs.set(id, seq)
    }),
  )
  return quotaSeqs
}

export async function startSessions(): Promise<void> {
  const mine = ++generation
  const [listed, quotaSeqs, quotaSeq] = await Promise.all([
    loadMachine('local'),
    loadMachines(mine),
    loadQuotas(),
  ])
  if (eventsStarted || mine !== generation || !listed) return
  eventsStarted = true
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

export async function reloadSessions(m: MachineId = 'local'): Promise<void> {
  if (m === 'local') return startSessions()
  if (lists.has(m)) await Promise.all([loadList(m), loadOwners()])
}

export function registerTabSeq(id: string, seq: number, m: MachineId = 'local'): void {
  if (eventsStarted) return
  let seqs = tabSeqs.get(m)
  if (!seqs) tabSeqs.set(m, (seqs = new Map()))
  const known = seqs.get(id)
  seqs.set(id, known === undefined ? seq : Math.min(known, seq))
}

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
  resetTeamTasks()
  clearPendingPictures()
  clearPendingFiles()
  clearRequestDrafts()
  resetCommands()
  resetUsage()
  resetWatches()
  resetTerminals()
}

function onListEvent(e: SessionEvent) {
  const st = lists.get(e.machine)
  if (!st || st.sessions === null) return
  const meta = metaOf(e.machine)
  meta.whileLoading?.push(e)
  if (e.seq <= meta.listSeq) return
  if (['session.added', 'session.updated', 'session.state', 'session.patch'].includes(e.type)) {
    meta.changedAt.set(e.session, e.seq)
  }
  const m = e.machine
  switch (e.type) {
    case 'session.added':
      putSession(filled(e.data as Session), m)
      break
    case 'session.removed':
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
  'script',
] as const

const REFRESH_UPDATES_MS = 1000
let refreshTimer: ReturnType<typeof setTimeout> | undefined

export function refreshUpdatesSoon(): void {
  if (refreshTimer !== undefined) return
  const mine = generation
  refreshTimer = setTimeout(() => {
    refreshTimer = undefined
    void listMachines().then(
      (list) => {
        if (mine === generation) setUpdateInfo(list)
      },
      () => {},
    )
  }, REFRESH_UPDATES_MS)
}

let checkingUpdates = false

export async function checkUpdates(): Promise<void> {
  if (checkingUpdates) return
  checkingUpdates = true
  const mine = generation
  try {
    await checkForUpdate()
    if (mine === generation) refreshUpdatesSoon()
  } catch {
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
      if (next.state === 'offline') st.offline = true
      else if (next.state === 'connected') st.offline = false
      st.incompatible = next.compatible === false
      followMachine(e.id, st.offline)
      noteMachineStates(false)
      return
    }
    case 'machine.script': {
      const script = (e.data?.script ?? null) as MachineView['script']
      machinesState.list = machinesState.list.map((x) => (x.id === e.id ? { ...x, script } : x))
      return
    }
    case 'machine.added': {
      if (e.id === null || machinesState.list.some((x) => x.id === e.id)) return
      const added = e.id
      const mine = generation
      void listMachines().then(
        (list) => {
          if (mine !== generation || !list.machines.some((x) => x.id === added)) return
          setMachines(list.machines)
          setUpdateInfo(list)
          noteMachineStates(false)
          void loadMachine(added)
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
      if (!isUnderway(update)) refreshUpdatesSoon()
      return
    }
  }
}

onSessionEvent(onListEvent)
onResync(() => {
  if (eventsStarted) void startSessions()
})
onMachineEvent(onMachine)
onMachineResync((m) => {
  if (!eventsStarted || !machinesState.order.includes(m)) return
  void loadMachine(m)
})
onAgentEvent((e) => {
  if (e.type !== 'agent.account' || !eventsStarted) return
  if (lists.has(e.machine)) void loadList(e.machine)
})

onAgentEvent((e) => {
  if (e.type === 'launches.changed' && e.machine === 'local' && eventsStarted) void loadOwners()
})
onStartedElsewhere((m) => {
  if (eventsStarted) void reloadSessions(m)
})

export function watchSignIn(): void {
  watch(
    () => session.signedIn && session.phase === 'ready' && !lockState.locked,
    (ready) => {
      if (ready) startSessions()
      else if (!session.signedIn || lockState.locked) resetSessions()
    },
    { immediate: true },
  )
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

export function removeSessions(ids: string[], m: MachineId = 'local'): void {
  const gone = new Set(ids)
  const st = lists.get(m)
  if (st?.sessions) st.sessions = st.sessions.filter((s) => !gone.has(s.id))
}

function filled(s: Session): Session {
  return {
    ...s,
    turnRunning: typeof s.turnRunning === 'boolean' ? s.turnRunning : false,
    returning: s.returning === true,
    returnNotes: s.returnNotes ?? [],
    background: Array.isArray(s.background) ? s.background : [],
    attention: s.attention ?? null,
    pinnedAt: s.pinnedAt ?? null,
    lastSentAt: s.lastSentAt ?? null,
    folder: s.folder ?? unknownFolder(s.cwd),
    lead: s.lead ?? null,
    team: s.team ?? null,
    report: s.report ?? null,
    unread: s.unread ?? {},
    asks: s.asks ?? [],
    schedule: s.schedule ?? null,
  }
}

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
  returning: true,
  returnNotes: true,
  background: true,
  exitReason: true,
  resumable: true,
  agentStatus: true,
  agentHint: true,
  attention: true,
  pinnedAt: true,
  lastSentAt: true,
  autoCompact: true,
  folder: true,
  lead: true,
  team: true,
  report: true,
  unread: true,
  asks: true,
  schedule: true,
}
const PATCH_KEYS = Object.keys(PATCHABLE) as (keyof Session)[]

function patched(old: Session, data: Record<string, unknown>): Session {
  const next: Record<string, unknown> = { ...old }
  for (const key of PATCH_KEYS) if (key in data) next[key] = data[key]
  return next as unknown as Session
}

function sorted(list: Session[]): Session[] {
  return [...list].sort((a, b) => (a.id < b.id ? 1 : a.id > b.id ? -1 : 0))
}

function withMarksOf(s: Session, old: Session): Session {
  return {
    ...s,
    attention: old.attention,
    pinnedAt: old.pinnedAt,
    lastSentAt: old.lastSentAt,
    autoCompact: old.autoCompact,
    folder: old.folder,
    lead: old.lead,
    team: old.team,
    report: old.report,
    unread: old.unread,
    asks: old.asks,
    schedule: old.schedule,
  }
}

function putInPlace(s: Session, m: MachineId): void {
  const st = lists.get(m)
  const list = st?.sessions
  if (!st || !list || !list.some((o) => o.id === s.id)) return
  st.sessions = sorted(list.map((o) => (o.id === s.id ? s : o)))
}

function putSession(s: Session, m: MachineId): void {
  const st = lists.get(m)
  if (!st) return
  const list = (st.sessions ?? []).filter((o) => o.id !== s.id)
  st.sessions = sorted([...list, s])
}

export function replaceSession(s: Session, m: MachineId = 'local'): void {
  const old = lists.get(m)?.sessions?.find((o) => o.id === s.id)
  if (old) putInPlace(withMarksOf(s, old), m)
}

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
  if (metas.get(m) === meta && newest() === before) replaceSession(filled(s), m)
}

export async function replaceStartedTeam<T>(m: MachineId, ask: () => Promise<T>): Promise<T> {
  const answered = await ask()
  await loadOwners()
  if (lists.has(m)) await loadList(m)
  return answered
}

export function replaceSessionFrom(s: Session, seq: number, m: MachineId = 'local'): void {
  if (!lists.has(m)) return
  const meta = metaOf(m)
  if ((meta.changedAt.get(s.id) ?? meta.listSeq) > seq) return
  replaceSession(filled(s), m)
}

export function addSession(s: Session, m: MachineId = 'local'): void {
  const old = lists.get(m)?.sessions?.find((o) => o.id === s.id)
  putSession(old ? withMarksOf(s, old) : filled(s), m)
}

export function kindOf(agentId: string, m: MachineId = 'local'): string {
  return sessionsOf(m).agents?.find((a) => a.id === agentId)?.kind ?? ''
}

export type GroupStatus =
  | 'waiting'
  | 'failed'
  | 'done'
  | 'working'
  | 'background'
  | 'idle'
  | 'ended'

export type SessionStatus = GroupStatus | 'waitingLead'

export const STATUS_ORDER: readonly GroupStatus[] = [
  'waiting',
  'failed',
  'done',
  'working',
  'background',
  'idle',
  'ended',
]

export function sessionRoute(m: MachineId, id: string): RouteLocationRaw {
  return sessionPath(m, id)
}

type Shown = { machine: MachineId; id: string }

const shownRef = shallowRef<readonly Shown[]>([])
export const shownSessions: Readonly<Ref<readonly Shown[]>> = shownRef

export function isShown(m: MachineId, id: string): boolean {
  return shownRef.value.some((s) => s.machine === m && s.id === id)
}

function waitsForLead(s: Session): boolean {
  const open = (s.asks ?? []).filter((a) => a.outcome === null)
  return open.length > 0 && open.every((a) => a.to === 'lead')
}

export function statusOf(s: Session, shown: boolean = isShown('local', s.id)): SessionStatus {
  if (s.state === 'waiting') return waitsForLead(s) ? 'waitingLead' : 'waiting'
  if (!shown) {
    if (s.attention === 'failed') return 'failed'
    if (s.attention === 'done') return 'done'
  }
  if (s.state === 'ended') return 'ended'
  if (s.turnRunning) return 'working'
  return (s.background ?? []).length > 0 ? 'background' : 'idle'
}

export function startSeenReporter(): void {
  const visible = ref(document.visibilityState === 'visible')
  const onVisibility = () => {
    visible.value = document.visibilityState === 'visible'
  }
  document.addEventListener('visibilitychange', onVisibility)
  const keyOf = (s: Shown) => `${s.machine}/${s.id}`
  const signedOut = () => session.phase === 'ready' && !session.signedIn
  const inFront = () =>
    visible.value && !signedOut() && !lockState.locked ? shownInParts() : []
  watch(
    () => inFront().map(keyOf).join('\n'),
    () => {
      shownRef.value = inFront().map(({ machine, id }) => ({ machine, id }))
    },
    { immediate: true, flush: 'sync' },
  )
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

export function isAtWork(s: Session): boolean {
  return s.state === 'running' && (s.turnRunning || (s.background ?? []).length > 0)
}

export function titleOf(s: Session): string {
  return s.title || texts.untitledConversation
}
