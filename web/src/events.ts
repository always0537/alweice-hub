// The core's live events over one WebSocket, `/api/events` (same origin). The server only sends:
// `hello` first (with the id of the core's run), then `resync` when what was missed cannot be
// given, then every event, each numbered by `seq`. A connection that drops is opened again after
// a second, from the last `seq` received and the run `hello` named; while that goes on the app
// shows "Reconnecting…" (not before the first connection worked). Closed with 4401, the sign-in
// is gone: the app signs out and goes to /login, as after an HTTP 401.

import { reactive } from 'vue'
import { session } from './session'

/** One event of a session: `type` is `session.<what>`, `data` as the core sends it. */
export interface SessionEvent {
  seq: number
  type: string
  session: string
  // The shape depends on `type`; the handlers read what they need.
  data: any
}

/** One event of an agent (no session): `agent.<what>`, `data` as the core sends it. */
export interface AgentEvent {
  seq: number
  type: string
  session: null
  // The shape depends on `type`; the handlers read what they need.
  data: any
}

interface Message {
  seq: number
  type: string
  session: string | null
  data: Record<string, unknown>
}

/** The close code for a sign-in that is no longer valid. */
export const SIGNED_OUT = 4401
/** How long to wait before connecting again. */
export const RECONNECT_MS = 1000

export const eventsState = reactive({
  /** The connection dropped after it had worked, and is being opened again. */
  reconnecting: false,
})

const sessionListeners = new Set<(e: SessionEvent) => void>()
const agentListeners = new Set<(e: AgentEvent) => void>()
const resyncListeners = new Set<() => void>()

/** Calls `listener` with every session event; returns how to stop. */
export function onSessionEvent(listener: (e: SessionEvent) => void): () => void {
  sessionListeners.add(listener)
  return () => sessionListeners.delete(listener)
}

/** Calls `listener` with every event of no session (but `hello` and `resync`); returns how to stop. */
export function onAgentEvent(listener: (e: AgentEvent) => void): () => void {
  agentListeners.add(listener)
  return () => agentListeners.delete(listener)
}

/** Calls `listener` when what was missed cannot be given: everything is to be read again. */
export function onResync(listener: () => void): () => void {
  resyncListeners.add(listener)
  return () => resyncListeners.delete(listener)
}

let socket: WebSocket | null = null
let retry: ReturnType<typeof setTimeout> | undefined
let running = false
let connected = false
let lastSeq = 0
let run = ''

/** Connects from `since` of the run `runId`, and keeps connecting until `stopEvents`. */
export function startEvents(since: number, runId: string): void {
  stopEvents()
  running = true
  lastSeq = since
  run = runId
  connect()
}

/** Closes the connection and does not open it again. */
export function stopEvents(): void {
  running = false
  connected = false
  eventsState.reconnecting = false
  clearTimeout(retry)
  const old = socket
  socket = null
  old?.close()
}

function connect() {
  const scheme = location.protocol === 'https:' ? 'wss:' : 'ws:'
  const query = `since=${lastSeq}&run=${encodeURIComponent(run)}`
  const ws = new WebSocket(`${scheme}//${location.host}/api/events?${query}`)
  socket = ws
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
    if (!running) return
    if (connected) eventsState.reconnecting = true
    retry = setTimeout(connect, RECONNECT_MS)
  }
}

function receive(message: Message) {
  switch (message.type) {
    case 'hello':
      run = String(message.data.run ?? '')
      connected = true
      eventsState.reconnecting = false
      return
    case 'resync':
      lastSeq = message.seq
      for (const listener of [...resyncListeners]) listener()
      return
  }
  if (message.seq > lastSeq) lastSeq = message.seq
  if (message.session === null) {
    const event = message as AgentEvent
    for (const listener of [...agentListeners]) listener(event)
    return
  }
  const event = message as SessionEvent
  for (const listener of [...sessionListeners]) listener(event)
}
