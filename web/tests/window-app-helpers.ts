import { afterEach, beforeEach, vi } from 'vitest'
import { startDrags, stopDrags } from '../src/windows/drag'
import { startFind, stopFind } from '../src/windows/find'
import { decideMe } from '../src/windows/me'
import { stopMessages } from '../src/windows/messages'
import { startMoves, stopMoves } from '../src/windows/move'
import { putRecord } from '../src/windows/records'
import { startScreens, stopScreens } from '../src/windows/screens'
import { oneEmptyPart } from '../src/workspace/parts'
import { setTabsStart } from '../src/workspace/tabs'
import { FakeBroadcastChannel, settle } from './harness'
import { part, row, start } from './split-helpers'

export const G = 'a'.repeat(32)
export const ID = 'b'.repeat(32)
export const OTHER = 'c'.repeat(32)

export let open: ReturnType<typeof vi.fn>
let said: Record<string, unknown>[] = []
export const saidOf = (type: string) => said.filter((m) => m.type === type)
let answers = false
export function othersAnswer(): void {
  answers = true
}
let channel: FakeBroadcastChannel
export async function say(type: string, fields: object): Promise<void> {
  channel.postMessage({ v: 1, type, group: G, ...fields })
  await settle()
}

export function useWindowApp(): void {
  beforeEach(() => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'Date'] })
    open = vi.fn(() => ({ location: { href: 'about:blank', replace: vi.fn() }, close: vi.fn() }))
    vi.stubGlobal('open', open)
    said = []
    answers = false
  })
  afterEach(() => {
    stopWindow()
    vi.useRealTimers()
  })
}

export function stopWindow(): void {
  stopScreens()
  stopDrags()
  stopFind()
  stopMoves()
  stopMessages()
  window.name = ''
}

export async function inWindow(id: string, ...parts: ReturnType<typeof part>[]): Promise<void> {
  window.name = `alweice.${G}.${id}`
  await decideMe()
  await vi.advanceTimersByTimeAsync(200)
  channel = new FakeBroadcastChannel('alweice-windows')
  channel.onmessage = (e) => {
    const m = e.data as Record<string, unknown>
    said.push(m)
    if (m.type === 'who-is' && answers) {
      channel.postMessage({ v: 1, type: 'i-am', group: G, ask: m.ask })
    }
  }
  putRecord(OTHER, { v: 1, at: 1, layout: oneEmptyPart('a1'), bounds: null })
  setTabsStart({ window: '' })
  void startFind()
  void startMoves()
  void startDrags()
  void startScreens()
  await start(row(...parts))
}

export async function wait(ms: number): Promise<void> {
  await vi.advanceTimersByTimeAsync(ms)
  await settle()
}
