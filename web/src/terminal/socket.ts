import { readonly, ref, type Ref } from 'vue'
import { type MachineId, type TerminalEndReason, terminalSocketUrl } from '../api'
import { endedByCode, endedBySignIn } from '../events'
import { piecesOf } from './input'
import type { ScreenStart } from './playback'
import type { Size } from './xterm'

export type Link = 'connecting' | 'open' | 'reconnecting' | 'offline'

export interface TerminalSocketEvents {
  opened(): void
  screen(screen: ScreenStart): void
  output(data: Uint8Array): void
  screenEnd(): void
  ended(reason: TerminalEndReason): void
  removed(): Promise<void>
}

export interface TerminalSocket {
  link: Readonly<Ref<Link>>
  input(data: string, isTyped: boolean): void
  size(size: Size, claim: boolean): void
  colors(fg: string, bg: string): void
  ack(bytes: number): void
  reconnect(): void
  close(): void
}

const REMOVED = 4404
const OFFLINE = 4409
const CONNECT_AGAIN = 4410
/** What the browser says when the connection ended without a code. */
const WITHOUT_CODE = [1005, 1006]

const RETRY_MS = [1000, 2000, 4000, 5000]
const SILENT_MS = 6000

const ACK_BYTES = 64 * 1024
const MAX_BUFFERED = 64 * 1024
const BUFFERED_LOOK_MS = 50

type Said =
  | ({ type: 'screen' } & ScreenStart)
  | { type: 'screen-end' }
  | { type: 'beat'; n: number }
  | { type: 'ended'; reason: TerminalEndReason }

export function openTerminalSocket(
  m: MachineId,
  id: string,
  on: TerminalSocketEvents,
): TerminalSocket {
  const link = ref<Link>('connecting')
  let socket: WebSocket | null = null
  let beat = 0
  let unacked = 0
  let waiting: { data: string; typed: boolean }[] = []
  let look: ReturnType<typeof setTimeout> | undefined
  let silence: ReturnType<typeof setTimeout> | undefined
  let retry: ReturnType<typeof setTimeout> | undefined
  let failures = 0
  let turn = 0

  function connect(): void {
    turn++
    clearTimeout(retry)
    const ws = new WebSocket(terminalSocketUrl(m, id))
    ws.binaryType = 'arraybuffer'
    socket = ws
    unacked = 0
    waitForSound()
    ws.onopen = () => {
      if (socket === ws) on.opened()
    }
    ws.onmessage = ({ data }: MessageEvent) => {
      if (socket !== ws) return
      waitForSound()
      if (typeof data === 'string') hear(data)
      else on.output(new Uint8Array(data as ArrayBuffer))
    }
    ws.onclose = ({ code }: CloseEvent) => {
      if (socket !== ws) return
      leave()
      void follow(code)
    }
  }

  function waitForSound(): void {
    clearTimeout(silence)
    silence = setTimeout(() => {
      leave()
      void follow(WITHOUT_CODE[0]!)
    }, SILENT_MS)
  }

  async function follow(code: number): Promise<void> {
    if (endedByCode(code)) return
    if (code === CONNECT_AGAIN) {
      link.value = 'connecting'
      connect()
      return
    }
    if (code === OFFLINE) {
      link.value = 'offline'
      return
    }
    link.value = 'reconnecting'
    const mine = turn
    const isWaiting = () => mine === turn
    if (code === REMOVED) await on.removed()
    if (WITHOUT_CODE.includes(code)) await endedBySignIn(isWaiting)
    if (!isWaiting()) return
    retry = setTimeout(connect, RETRY_MS[Math.min(failures, RETRY_MS.length - 1)])
    failures++
  }

  function leave(): void {
    const ws = socket
    socket = null
    waiting = []
    clearTimeout(look)
    look = undefined
    clearTimeout(silence)
    ws?.close()
  }

  function close(): void {
    turn++
    clearTimeout(retry)
    leave()
  }

  function hear(text: string): void {
    let said: Said
    try {
      said = JSON.parse(text) as Said
    } catch {
      return
    }
    switch (said.type) {
      case 'screen':
        return on.screen(said)
      case 'screen-end':
        return on.screenEnd()
      case 'beat':
        beat = said.n
        failures = 0
        link.value = 'open'
        return
      case 'ended':
        on.ended(said.reason)
    }
  }

  function say(message: object): void {
    if (socket?.readyState === WebSocket.OPEN) socket.send(JSON.stringify(message))
  }

  function sendWaiting(): void {
    look = undefined
    while (waiting.length > 0 && socket !== null && socket.bufferedAmount <= MAX_BUFFERED) {
      say({ type: 'input', ...waiting.shift()!, beat })
    }
    if (waiting.length > 0) look = setTimeout(sendWaiting, BUFFERED_LOOK_MS)
  }

  connect()
  return {
    link: readonly(link),
    input(data, typed) {
      if (link.value !== 'open') return
      waiting.push(...piecesOf(data).map((piece) => ({ data: piece, typed })))
      if (look === undefined) sendWaiting()
    },
    size: ({ cols, rows }, claim) => say({ type: 'size', cols, rows, claim }),
    colors: (fg, bg) => say({ type: 'colors', fg, bg }),
    ack(bytes) {
      unacked += bytes
      for (; unacked >= ACK_BYTES; unacked -= ACK_BYTES) say({ type: 'ack', bytes: ACK_BYTES })
    },
    reconnect() {
      close()
      link.value = 'reconnecting'
      failures = 0
      connect()
    },
    close,
  }
}
