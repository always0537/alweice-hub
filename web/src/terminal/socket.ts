import { readonly, ref, type Ref } from 'vue'
import { type MachineId, terminalSocketUrl } from '../api'
import { piecesOf } from './input'
import type { ScreenStart } from './playback'
import type { Size } from './xterm'

export type Link = 'connecting' | 'open' | 'closed'

export interface TerminalSocketEvents {
  opened(): void
  screen(screen: ScreenStart): void
  output(data: Uint8Array): void
  screenEnd(): void
}

export interface TerminalSocket {
  link: Readonly<Ref<Link>>
  input(data: string, isTyped: boolean): void
  size(size: Size, claim: boolean): void
  colors(fg: string, bg: string): void
  ack(bytes: number): void
  close(): void
}

const ACK_BYTES = 64 * 1024
const MAX_BUFFERED = 64 * 1024
const BUFFERED_LOOK_MS = 50

type Said =
  | ({ type: 'screen' } & ScreenStart)
  | { type: 'screen-end' }
  | { type: 'beat'; n: number }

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

  function connect(): void {
    const ws = new WebSocket(terminalSocketUrl(m, id))
    ws.binaryType = 'arraybuffer'
    socket = ws
    unacked = 0
    ws.onopen = () => {
      if (socket === ws) on.opened()
    }
    ws.onmessage = ({ data }: MessageEvent) => {
      if (socket !== ws) return
      if (typeof data === 'string') hear(data)
      else on.output(new Uint8Array(data as ArrayBuffer))
    }
    ws.onclose = () => {
      if (socket !== ws) return
      leave()
      link.value = 'closed'
    }
  }

  function leave(): void {
    const ws = socket
    socket = null
    waiting = []
    clearTimeout(look)
    look = undefined
    ws?.close()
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
        link.value = 'open'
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
    close: leave,
  }
}
