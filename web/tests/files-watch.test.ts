import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { effectScope } from 'vue'
import type { MachineView } from '../src/api'
import { eventsState, startEvents, stopEvents } from '../src/events'
import type { StatItem } from '../src/files/api'
import { FALLBACK_MS, RENEW_MS, watchStat, type WatchChange } from '../src/files/watch'
import { machinesState } from '../src/machines'
import { resetSessions } from '../src/sessions'
import { answer, calls, error, lastSocket, later, useFakeCore } from './harness'

useFakeCore()

beforeEach(() => {
  vi.useFakeTimers()
})

afterEach(() => {
  stopEvents()
  vi.useRealTimers()
  machinesState.localOs = null
})

const WATCH = 'POST /api/files/watch'
const STAT = 'POST /api/files/stat'
const REMOTE_WATCH = 'POST /api/machines/m1/api/files/watch'
const REMOTE_STAT = 'POST /api/machines/m1/api/files/stat'

const file = (path: string, mtime = 1, size = 10): StatItem => ({ path, kind: 'file', size, mtime })
const items = (...list: StatItem[]) => ({ status: 200, body: { items: list } })
const watching = (lease: string, fallback: string[] = []) => ({
  status: 200,
  body: { lease, watching: [], fallback },
})

const flush = () => vi.advanceTimersByTimeAsync(0)

const bodies = (key: string) =>
  calls
    .filter((c) => `${c.method} ${c.path}` === key)
    .map((c) => JSON.parse(c.body ?? '{}') as { paths: string[]; lease?: string })

function heard() {
  const seen: WatchChange[] = []
  return { seen, onChange: (c: WatchChange) => seen.push(c) }
}

function openEvents() {
  startEvents(0, 'R0')
  lastSocket().serverOpen()
  lastSocket().serverSend({
    machine: 'local',
    seq: 0,
    type: 'hello',
    session: null,
    data: { run: 'R0' },
  })
}

let seq = 0
function filesChanged(paths: string[], machine = 'local') {
  lastSocket().serverSend({
    machine,
    seq: ++seq,
    type: 'files.changed',
    session: null,
    data: { paths },
  })
}

const machine = (over: Partial<MachineView> = {}): MachineView => ({
  id: 'm1',
  name: 'm1',
  target: 'wc@m1',
  os: 'linux',
  state: 'connected',
  reason: null,
  actions: [],
  warnings: [],
  compatible: true,
  remoteVersion: '0.9.0',
  remoteApi: 1,
  features: ['files'],
  ...over,
})

describe('watchStat', () => {
  it('asks for one lease per machine with every path, and keeps it (V18)', async () => {
    answer(WATCH, watching('L1'))
    answer(STAT, items(file('/a'), file('/b')), items(file('/b')))
    const stopA = watchStat('local', ['/a'], () => {})
    const stopB = watchStat('local', ['/b'], () => {})
    await flush()
    expect(bodies(WATCH)).toEqual([{ paths: ['/a', '/b'] }])
    stopA()
    await flush()
    expect(bodies(WATCH).at(-1)).toEqual({ paths: ['/b'], lease: 'L1' })
    stopB()
    await flush()
    const sent = calls.length
    await vi.advanceTimersByTimeAsync(RENEW_MS * 3)
    expect(calls.length).toBe(sent)
  })

  it('stats the paths at once and tells each where it starts (V19)', async () => {
    answer(WATCH, watching('L1'))
    answer(STAT, items(file('/a'), file('/b', 2)))
    const { seen, onChange } = heard()
    watchStat('local', ['/a', '/b'], onChange)
    await flush()
    expect(bodies(STAT)).toEqual([{ paths: ['/a', '/b'] }])
    expect(seen).toEqual([
      { type: 'changed', item: file('/a') },
      { type: 'changed', item: file('/b', 2) },
    ])
  })

  it('stats what an event names and tells only of a change (V20)', async () => {
    openEvents()
    answer(WATCH, watching('L1'))
    answer(STAT, items(file('/a'), file('/b')), items(file('/a')), items(file('/a', 2)))
    const { seen, onChange } = heard()
    watchStat('local', ['/a', '/b'], onChange)
    await flush()
    seen.length = 0

    filesChanged(['/a/', '/elsewhere'])
    await flush()
    expect(bodies(STAT).at(-1)).toEqual({ paths: ['/a'] })
    expect(seen).toEqual([])

    filesChanged(['/a'])
    await flush()
    expect(seen).toEqual([{ type: 'changed', item: file('/a', 2) }])

    const sent = bodies(STAT).length
    filesChanged(['/elsewhere'])
    await flush()
    expect(bodies(STAT)).toHaveLength(sent)
  })

  it('renews the lease and stats every path every 30 seconds, also hidden (V21)', async () => {
    Object.defineProperty(document, 'visibilityState', { value: 'hidden', configurable: true })
    try {
      answer(WATCH, watching('L1'))
      answer(STAT, items(file('/a'), file('/b')))
      watchStat('local', ['/a', '/b'], () => {})
      await flush()
      await vi.advanceTimersByTimeAsync(RENEW_MS)
      expect(bodies(WATCH)).toEqual([
        { paths: ['/a', '/b'] },
        { paths: ['/a', '/b'], lease: 'L1' },
      ])
      expect(bodies(STAT)).toEqual([{ paths: ['/a', '/b'] }, { paths: ['/a', '/b'] }])
    } finally {
      Object.defineProperty(document, 'visibilityState', { value: 'visible', configurable: true })
    }
  })

  it('stats what the core could not watch every 2 seconds (V22)', async () => {
    answer(WATCH, watching('L1', ['/n']))
    answer(STAT, items(file('/a'), file('/n')), items(file('/n')), items(file('/n', 5)))
    const { seen, onChange } = heard()
    watchStat('local', ['/a', '/n'], onChange)
    await flush()
    seen.length = 0
    await vi.advanceTimersByTimeAsync(FALLBACK_MS)
    expect(bodies(STAT).at(-1)).toEqual({ paths: ['/n'] })
    expect(seen).toEqual([])
    await vi.advanceTimersByTimeAsync(FALLBACK_MS)
    expect(bodies(STAT)).toHaveLength(3)
    expect(seen).toEqual([{ type: 'changed', item: file('/n', 5) }])
  })

  it('never has two stats of one machine on the way (V23)', async () => {
    openEvents()
    const slow = later()
    answer(WATCH, watching('L1'))
    answer(STAT, items(file('/a'), file('/b')), slow.reply, items(file('/a'), file('/b')))
    watchStat('local', ['/a', '/b'], () => {})
    await flush()
    filesChanged(['/a'])
    await flush()
    expect(bodies(STAT)).toHaveLength(2)
    filesChanged(['/b'])
    filesChanged(['/a'])
    await flush()
    expect(bodies(STAT)).toHaveLength(2)
    slow.give(items(file('/a')))
    await flush()
    expect(bodies(STAT)).toHaveLength(3)
    expect(bodies(STAT).at(-1)).toEqual({ paths: ['/b', '/a'] })
  })

  it('tells of another machine going offline and coming back (V24)', async () => {
    machinesState.list = [machine()]
    answer(REMOTE_WATCH, watching('L1'))
    answer(REMOTE_STAT, items(file('/a')), items(file('/a', 2)))
    const { seen, onChange } = heard()
    watchStat('m1', ['/a'], onChange)
    await flush()
    seen.length = 0

    machinesState.list = [machine({ state: 'offline' })]
    await flush()
    expect(seen).toEqual([{ type: 'offline' }])
    const sent = calls.length
    await vi.advanceTimersByTimeAsync(RENEW_MS * 2)
    expect(calls.length).toBe(sent)

    machinesState.list = [machine()]
    await flush()
    expect(bodies(REMOTE_WATCH).at(-1)).toEqual({ paths: ['/a'], lease: 'L1' })
    expect(seen).toEqual([
      { type: 'offline' },
      { type: 'online' },
      { type: 'changed', item: file('/a', 2) },
    ])
  })

  it('goes on for the others once the view that watched first is gone', async () => {
    machinesState.list = [machine()]
    answer(REMOTE_WATCH, watching('L1'))
    answer(REMOTE_STAT, items(file('/a')))
    const view = effectScope()
    const stopFirst = view.run(() => watchStat('m1', ['/a'], () => {}))!
    const { seen, onChange } = heard()
    watchStat('m1', ['/a'], onChange)
    await flush()
    stopFirst()
    view.stop()
    machinesState.list = [machine({ state: 'offline' })]
    await flush()
    expect(seen.at(-1)).toEqual({ type: 'offline' })
    machinesState.list = [machine()]
    await flush()
    expect(seen).toContainEqual({ type: 'online' })
  })

  it('watches again when the event socket is back (V24)', async () => {
    answer(WATCH, watching('L1'))
    answer(STAT, items(file('/a')))
    const { seen, onChange } = heard()
    watchStat('local', ['/a'], onChange)
    await flush()
    eventsState.reconnecting = true
    await flush()
    eventsState.reconnecting = false
    await flush()
    expect(bodies(WATCH)).toEqual([{ paths: ['/a'] }, { paths: ['/a'], lease: 'L1' }])
    expect(bodies(STAT)).toHaveLength(2)
    expect(seen.map((c) => c.type)).toEqual(['changed'])
  })

  it('the socket back while the lease is on its way still stats every path after', async () => {
    const first = later()
    const second = later()
    answer(WATCH, first.reply, second.reply)
    answer(STAT, items(file('/a')))
    watchStat('local', ['/a'], () => {})
    await flush()
    eventsState.reconnecting = true
    await flush()
    eventsState.reconnecting = false
    await flush()
    first.give(watching('L1'))
    await flush()
    expect(bodies(STAT)).toHaveLength(1)
    second.give(watching('L1'))
    await flush()
    expect(bodies(WATCH)).toEqual([{ paths: ['/a'] }, { paths: ['/a'], lease: 'L1' }])
    expect(bodies(STAT)).toHaveLength(2)
  })

  it('a request saying the machine is offline tells so too', async () => {
    machinesState.list = [machine()]
    answer(REMOTE_WATCH, watching('L1'))
    answer(REMOTE_STAT, error(424, 'MACHINE_OFFLINE', 'Offline.'))
    const { seen, onChange } = heard()
    watchStat('m1', ['/a'], onChange)
    await flush()
    expect(seen).toEqual([{ type: 'offline' }])
  })

  it('does nothing for an older Hub, and waits for an offline one (V25)', async () => {
    machinesState.list = [machine({ features: [] })]
    const old = heard()
    watchStat('m1', ['/a'], old.onChange)
    await flush()
    expect(calls).toEqual([])
    expect(old.seen).toEqual([])

    machinesState.list = [machine({ state: 'offline' })]
    const { seen, onChange } = heard()
    watchStat('m1', ['/a'], onChange)
    expect(seen).toEqual([{ type: 'offline' }])
    await flush()
    expect(calls).toEqual([])

    answer(REMOTE_WATCH, watching('L1'))
    answer(REMOTE_STAT, items(file('/a')))
    machinesState.list = [machine()]
    await flush()
    expect(bodies(REMOTE_WATCH)).toEqual([{ paths: ['/a'] }])
    expect(seen).toEqual([
      { type: 'offline' },
      { type: 'online' },
      { type: 'changed', item: file('/a') },
    ])
  })

  it('signing out or locking stops everything (V26)', async () => {
    answer(WATCH, watching('L1', ['/a']))
    answer(STAT, items(file('/a')))
    const stop = watchStat('local', ['/a'], () => {})
    await flush()
    resetSessions()
    const sent = calls.length
    await vi.advanceTimersByTimeAsync(RENEW_MS * 2)
    expect(calls.length).toBe(sent)
    expect(vi.getTimerCount()).toBe(0)
    expect(() => stop()).not.toThrow()
  })

  it('a listener that throws does not stop the others', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => {})
    answer(WATCH, watching('L1'))
    answer(STAT, items(file('/a')), items(file('/a')))
    watchStat('local', ['/a'], () => {
      throw new Error('boom')
    })
    const { seen, onChange } = heard()
    watchStat('local', ['/a'], onChange)
    await flush()
    expect(seen).toEqual([{ type: 'changed', item: file('/a') }])
    expect(errors).toHaveBeenCalled()
    errors.mockRestore()
  })

  it('hears an event for a path watched before the local OS was known', async () => {
    const path = 'D:\\Work\\File.txt'
    machinesState.localOs = null
    openEvents()
    answer(WATCH, watching('L1'))
    answer(STAT, items(file(path)), items(file(path, 2)))
    const { seen, onChange } = heard()
    watchStat('local', [path], onChange)
    await flush()
    seen.length = 0

    machinesState.localOs = 'windows'
    await flush()
    filesChanged([path])
    await flush()
    expect(seen).toEqual([{ type: 'changed', item: file(path, 2) }])
  })

  it('hears an event that comes right after the local OS is known', async () => {
    const path = 'D:\\Work\\File.txt'
    machinesState.localOs = null
    openEvents()
    answer(WATCH, watching('L1'))
    answer(STAT, items(file(path)), items(file(path, 2)))
    const { seen, onChange } = heard()
    watchStat('local', [path], onChange)
    await flush()
    seen.length = 0

    machinesState.localOs = 'windows'
    filesChanged([path])
    await flush()
    expect(seen).toEqual([{ type: 'changed', item: file(path, 2) }])
  })

  it('tells the first stat when the local OS became known while it was on its way', async () => {
    const path = 'D:\\Work\\File.txt'
    machinesState.localOs = null
    const slow = later()
    answer(WATCH, watching('L1'))
    answer(STAT, slow.reply)
    const { seen, onChange } = heard()
    watchStat('local', [path], onChange)
    await flush()
    expect(bodies(STAT)).toHaveLength(1)
    machinesState.localOs = 'windows'
    slow.give(items(file(path)))
    await flush()
    expect(seen).toEqual([{ type: 'changed', item: file(path) }])
  })
})
