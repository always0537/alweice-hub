// The core's live events over one WebSocket, `/api/events` (same origin). The server only sends:
// `hello` first (with the id of the core's run), then `resync` when what was missed cannot be
// given, then every event, each numbered by `seq`. A connection that drops is opened again after
// a second, from the last `seq` received and the run `hello` named; while that goes on the app
// shows "Reconnecting…" (not before the first connection worked). Closed with 4401, the sign-in
// is gone: the app signs out and goes to /login, as after an HTTP 401. Closed with 4423, this
// device is locked: the page locks and does not connect again (unlocking starts the events anew).
// A connection closed before its `hello` may have been refused (the browser only sees 1006): the
// auth state is read first, quietly, and the app signs out or locks when it says so.
//
// The core also relays the events of every other machine it manages (PRD-33, ADR-33-2), each in
// an envelope naming its `machine` and numbered by that machine's own `seq` in its own run: the
// local `seq` and each machine's are different counts, never compared with one another. So a
// cursor is kept per machine, and a connection asks for each (`m=<id>:<run>:<seq>`; `m=` alone
// when there is none, which still tells the core this app knows the cursors). `hello` names
// each machine's run; a machine whose events cannot be given gets a `machine.resync`. The
// `machine.*` events are the local core's own (envelope `local`, local `seq`): the machine
// they are about is `data.id`. Another machine's own `machine.*` events, relayed as they are, are
// about the machines it manages, not this Hub's (its `machine.update` of `local` is its own
// update, PRD-35): they are not passed on.
//
// `files.changed` (PRD-37 I16: watched paths that changed on that machine) goes to its own
// listeners, `onFilesChanged`, not to the agent ones.

import { reactive } from 'vue'
import { getAuthState, type AuthState, type MachineId } from './api'
import { lockedByCore } from './lock'
import { session } from './session'

/** One event of a session: `type` is `session.<what>`, `data` as the core sends it. */
export interface SessionEvent {
  /** The machine whose session it is; `seq` is that machine's. */
  machine: MachineId
  seq: number
  type: string
  session: string
  // The shape depends on `type`; the handlers read what they need.
  data: any
}

/** One event of an agent (no session): `agent.<what>`, `data` as the core sends it. */
export interface AgentEvent {
  /** The machine whose agent it is; `seq` is that machine's. */
  machine: MachineId
  seq: number
  type: string
  session: null
  // The shape depends on `type`; the handlers read what they need.
  data: any
}

/**
 * One `machine.<what>` event but `machine.resync` (a local event, local `seq`): `id` is the
 * machine it is about (`data.id`); `null` for `machine.add`, which names its job (`data.job`).
 */
export interface MachineEvent {
  seq: number
  type: string
  id: string | null
  // The shape depends on `type`; the handlers read what they need.
  data: any
}

/** Watched paths that changed on `machine` (`files.changed`). */
export interface FilesChanged {
  machine: MachineId
  paths: string[]
}

/** Where the events of one other machine go on from: its run, and the last `seq` received. */
export interface MachineCursor {
  run: string
  seq: number
}

interface Message {
  /** Missing from the local core's own events in older tests and cores: `local`. */
  machine?: string
  seq: number
  type: string
  session: string | null
  data: Record<string, unknown>
}

/** The close code for a sign-in that is no longer valid. */
export const SIGNED_OUT = 4401
/** The close code for a device that is locked. */
export const LOCKED = 4423
/** How long to wait before connecting again. */
export const RECONNECT_MS = 1000

export const eventsState = reactive({
  /** The connection dropped after it had worked, and is being opened again. */
  reconnecting: false,
})

const sessionListeners = new Set<(e: SessionEvent) => void>()
const agentListeners = new Set<(e: AgentEvent) => void>()
const resyncListeners = new Set<() => void>()
const machineResyncListeners = new Set<(m: MachineId) => void>()
const machineListeners = new Set<(e: MachineEvent) => void>()
const filesListeners = new Set<(e: FilesChanged) => void>()

/** Calls `listener` with every session event, of every machine; returns how to stop. */
export function onSessionEvent(listener: (e: SessionEvent) => void): () => void {
  sessionListeners.add(listener)
  return () => sessionListeners.delete(listener)
}

/**
 * Calls `listener` with every event of no session, of every machine (but `hello`, `resync`,
 * `machine.*` and `files.changed`); returns how to stop.
 */
export function onAgentEvent(listener: (e: AgentEvent) => void): () => void {
  agentListeners.add(listener)
  return () => agentListeners.delete(listener)
}

/**
 * Calls `listener` when what was missed of this machine cannot be given: everything of it is to
 * be read again.
 */
export function onResync(listener: () => void): () => void {
  resyncListeners.add(listener)
  return () => resyncListeners.delete(listener)
}

/**
 * Calls `listener` with the machine whose missed events cannot be given (`machine.resync`):
 * everything of that machine is to be read again.
 */
export function onMachineResync(listener: (m: MachineId) => void): () => void {
  machineResyncListeners.add(listener)
  return () => machineResyncListeners.delete(listener)
}

/** Calls `listener` with every `machine.*` event but `machine.resync`; returns how to stop. */
export function onMachineEvent(listener: (e: MachineEvent) => void): () => void {
  machineListeners.add(listener)
  return () => machineListeners.delete(listener)
}

/** Calls `listener` with every `files.changed`, of every machine; returns how to stop. */
export function onFilesChanged(listener: (e: FilesChanged) => void): () => void {
  filesListeners.add(listener)
  return () => filesListeners.delete(listener)
}

let socket: WebSocket | null = null
let retry: ReturnType<typeof setTimeout> | undefined
let running = false
let connected = false
// Whether the connection open now has had its `hello`.
let greeted = false
// Bumped on every stop: a read of the auth state that comes back later is dropped.
let epoch = 0
let lastSeq = 0
let run = ''
// Each other machine's cursor, by id.
const cursors = new Map<string, MachineCursor>()

/**
 * Connects from `since` of the run `runId`, and each other machine from its cursor in
 * `machines`, and keeps connecting until `stopEvents`.
 */
export function startEvents(
  since: number,
  runId: string,
  machines: Record<string, MachineCursor> = {},
): void {
  stopEvents()
  running = true
  lastSeq = since
  run = runId
  cursors.clear()
  for (const [id, c] of Object.entries(machines)) {
    if (id !== 'local') cursors.set(id, { run: c.run, seq: c.seq })
  }
  connect()
}

/** Closes the connection and does not open it again. */
export function stopEvents(): void {
  running = false
  connected = false
  epoch++
  eventsState.reconnecting = false
  clearTimeout(retry)
  const old = socket
  socket = null
  old?.close()
}

function connect() {
  const scheme = location.protocol === 'https:' ? 'wss:' : 'ws:'
  const query = `since=${lastSeq}&run=${encodeURIComponent(run)}&${machinesQuery()}`
  const ws = new WebSocket(`${scheme}//${location.host}/api/events?${query}`)
  socket = ws
  greeted = false
  ws.onmessage = (e: MessageEvent) => {
    if (socket !== ws) return
    let message: Message
    try {
      message = JSON.parse(String(e.data)) as Message
    } catch {
      return
    }
    receive(message)
  }
  ws.onclose = (e: CloseEvent) => {
    if (socket !== ws) return
    socket = null
    if (e.code === SIGNED_OUT) {
      stopEvents()
      session.signedIn = false
      session.signedOutNotice = 'signedOut'
      return
    }
    if (e.code === LOCKED) {
      stopEvents()
      lockedByCore()
      return
    }
    if (!running) return
    if (connected) eventsState.reconnecting = true
    if (greeted) retry = setTimeout(connect, RECONNECT_MS)
    else void checkThenReconnect()
  }
}

/**
 * A connection closed before its `hello`: signed out or locked (the auth state, read quietly,
 * says so), or else connects again as usual. Not reading the state counts as neither.
 */
async function checkThenReconnect() {
  const mine = epoch
  let state: AuthState | null = null
  try {
    state = await getAuthState({ quiet: true })
  } catch {
    // Connect again as usual.
  }
  if (!running || mine !== epoch) return
  if (state && !state.signedIn) {
    stopEvents()
    session.signedIn = false
    session.signedOutNotice = 'signedOut'
    return
  }
  if (state?.locked) {
    stopEvents()
    lockedByCore()
    return
  }
  retry = setTimeout(connect, RECONNECT_MS)
}

/** Each other machine's cursor as the core reads it: `m=<id>:<run>:<seq>`, or `m=` for none. */
function machinesQuery(): string {
  if (cursors.size === 0) return 'm='
  return [...cursors]
    .map(([id, c]) => `m=${encodeURIComponent(id)}:${encodeURIComponent(c.run)}:${c.seq}`)
    .join('&')
}

/**
 * Takes each machine's run from `hello`. A machine whose run is not the one its cursor had has
 * started again and counts `seq` anew (the core sends its `machine.resync`).
 */
function greetMachines(machines: unknown) {
  if (typeof machines !== 'object' || machines === null) return
  for (const [id, value] of Object.entries(machines)) {
    const remoteRun = String(value ?? '')
    const c = cursors.get(id)
    if (!c) cursors.set(id, { run: remoteRun, seq: 0 })
    else if (c.run !== remoteRun) {
      if (c.run !== '') c.seq = 0
      c.run = remoteRun
    }
  }
}

function receive(message: Message) {
  switch (message.type) {
    case 'hello':
      run = String(message.data.run ?? '')
      greetMachines(message.data.machines)
      connected = true
      greeted = true
      eventsState.reconnecting = false
      return
    case 'resync':
      lastSeq = message.seq
      for (const listener of [...resyncListeners]) listener()
      return
  }
  const machine = message.machine ?? 'local'
  if (machine === 'local') {
    if (message.seq > lastSeq) lastSeq = message.seq
  } else {
    const c = cursors.get(machine)
    if (!c) cursors.set(machine, { run: '', seq: message.seq })
    else if (message.seq > c.seq) c.seq = message.seq
  }
  if (message.type.startsWith('machine.')) {
    if (machine !== 'local') return
    const id = typeof message.data?.id === 'string' ? message.data.id : null
    if (message.type === 'machine.removed' && id !== null) cursors.delete(id)
    if (message.type === 'machine.resync') {
      if (id !== null) for (const listener of [...machineResyncListeners]) listener(id)
      return
    }
    const event: MachineEvent = { seq: message.seq, type: message.type, id, data: message.data }
    for (const listener of [...machineListeners]) listener(event)
    return
  }
  if (message.type === 'files.changed') {
    const paths: unknown = message.data?.paths
    if (!Array.isArray(paths) || !paths.every((p) => typeof p === 'string')) return
    const event: FilesChanged = { machine, paths: paths as string[] }
    for (const listener of [...filesListeners]) listener(event)
    return
  }
  if (message.session === null) {
    const event = { ...message, machine } as AgentEvent
    for (const listener of [...agentListeners]) listener(event)
    return
  }
  const event = { ...message, machine } as SessionEvent
  for (const listener of [...sessionListeners]) listener(event)
}
