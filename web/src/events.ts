import { reactive } from 'vue'
import { getAuthState, type AuthState, type MachineId } from './api'
import { lockedByCore } from './lock'
import { session } from './session'

export interface SessionEvent {
  machine: MachineId
  seq: number
  type: string
  session: string
  data: any
}

export interface AgentEvent {
  machine: MachineId
  seq: number
  type: string
  session: null
  data: any
}

export interface MachineEvent {
  seq: number
  type: string
  id: string | null
  data: any
}

export interface FilesChanged {
  machine: MachineId
  paths: string[]
}

export interface MachineCursor {
  run: string
  seq: number
}

interface Message {
  machine?: string
  seq: number
  type: string
  session: string | null
  data: Record<string, unknown>
}

export const SIGNED_OUT = 4401
export const LOCKED = 4423
export const RECONNECT_MS = 1000

export const eventsState = reactive({
  reconnecting: false,
  since: null as number | null,
})

const sessionListeners = new Set<(e: SessionEvent) => void>()
const agentListeners = new Set<(e: AgentEvent) => void>()
const resyncListeners = new Set<() => void>()
const machineResyncListeners = new Set<(m: MachineId) => void>()
const machineListeners = new Set<(e: MachineEvent) => void>()
const filesListeners = new Set<(e: FilesChanged) => void>()

export function onSessionEvent(listener: (e: SessionEvent) => void): () => void {
  sessionListeners.add(listener)
  return () => sessionListeners.delete(listener)
}

export function onAgentEvent(listener: (e: AgentEvent) => void): () => void {
  agentListeners.add(listener)
  return () => agentListeners.delete(listener)
}

export function onResync(listener: () => void): () => void {
  resyncListeners.add(listener)
  return () => resyncListeners.delete(listener)
}

export function onMachineResync(listener: (m: MachineId) => void): () => void {
  machineResyncListeners.add(listener)
  return () => machineResyncListeners.delete(listener)
}

export function onMachineEvent(listener: (e: MachineEvent) => void): () => void {
  machineListeners.add(listener)
  return () => machineListeners.delete(listener)
}

export function onFilesChanged(listener: (e: FilesChanged) => void): () => void {
  filesListeners.add(listener)
  return () => filesListeners.delete(listener)
}

let socket: WebSocket | null = null
let retry: ReturnType<typeof setTimeout> | undefined
let running = false
let connected = false
let greeted = false
let epoch = 0
let lastSeq = 0
let run = ''
const cursors = new Map<string, MachineCursor>()

export function startEvents(
  since: number,
  runId: string,
  machines: Record<string, MachineCursor> = {},
): void {
  stopEvents()
  running = true
  lastSeq = since
  eventsState.since = since
  run = runId
  cursors.clear()
  for (const [id, c] of Object.entries(machines)) {
    if (id !== 'local') cursors.set(id, { run: c.run, seq: c.seq })
  }
  connect()
}

export function stopEvents(): void {
  running = false
  connected = false
  epoch++
  eventsState.reconnecting = false
  eventsState.since = null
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
    if (endedByCode(e.code) || !running) return
    if (connected) eventsState.reconnecting = true
    if (greeted) retry = setTimeout(connect, RECONNECT_MS)
    else void checkThenReconnect()
  }
}

async function checkThenReconnect() {
  const mine = epoch
  const isWaiting = () => running && mine === epoch
  await endedBySignIn(isWaiting)
  if (isWaiting()) retry = setTimeout(connect, RECONNECT_MS)
}

function signedOut() {
  stopEvents()
  session.signedIn = false
  session.signedOutNotice = 'signedOut'
}

function locked() {
  stopEvents()
  lockedByCore()
}

export function endedByCode(code: number): boolean {
  if (code === SIGNED_OUT) signedOut()
  else if (code === LOCKED) locked()
  else return false
  return true
}

/** The browser says only 1006 of a connection that was refused: the auth state tells why. */
export async function endedBySignIn(isWaiting: () => boolean): Promise<boolean> {
  let state: AuthState | null = null
  try {
    state = await getAuthState({ quiet: true })
  } catch {
  }
  if (!isWaiting() || state === null) return false
  if (!state.signedIn) signedOut()
  else if (state.locked) locked()
  else return false
  return true
}

function machinesQuery(): string {
  if (cursors.size === 0) return 'm='
  return [...cursors]
    .map(([id, c]) => `m=${encodeURIComponent(id)}:${encodeURIComponent(c.run)}:${c.seq}`)
    .join('&')
}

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
      eventsState.since = message.seq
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
