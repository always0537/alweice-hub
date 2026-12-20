// The files client (PRD-37 I9): the requests it makes and what it makes of the answers.
import { flushPromises } from '@vue/test-utils'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { ApiError, type MachineView } from '../src/api'
import {
  downloadUrl,
  encodeFileLink,
  filesSupport,
  listDir,
  rawUrl,
  readChunk,
  renewViewToken,
  resolveFileLink,
  statPaths,
  viewToken,
} from '../src/files/api'
import { machinesState } from '../src/machines'
import { session } from '../src/session'
import { startSessions } from '../src/sessions'
import { answer, calls, error, fakeFetch, lastSocket, useFakeCore } from './harness'

useFakeCore()

const machine = (id: string, over: Partial<MachineView> = {}): MachineView => ({
  id,
  name: id,
  target: `wc@${id}`,
  os: 'linux',
  state: 'connected',
  reason: null,
  actions: [],
  warnings: [],
  compatible: true,
  remoteVersion: '0.9.0',
  remoteApi: 1,
  ...over,
})

const page = {
  path: '/a b',
  parent: '/',
  roots: ['/'],
  total: 1,
  offset: 0,
  entries: [{ name: 'x', kind: 'file', hidden: false }],
  mtime: 5,
}

const paths = () => calls.map((c) => `${c.method} ${c.path}`)

describe('listDir', () => {
  afterEach(() => {
    vi.useRealTimers()
  })

  it('asks this machine or another one for a page', async () => {
    answer('GET /api/files/list?path=%2Fa%20b&offset=0', { status: 200, body: page })
    expect(await listDir('local', '/a b')).toEqual(page)
    answer('GET /api/machines/m1/api/files/list?path=C%3A%5Cx&offset=2000', {
      status: 200,
      body: page,
    })
    expect(await listDir('m1', 'C:\\x', 2000)).toEqual(page)
    expect(paths()).toEqual([
      'GET /api/files/list?path=%2Fa%20b&offset=0',
      'GET /api/machines/m1/api/files/list?path=C%3A%5Cx&offset=2000',
    ])
  })

  it("throws the core's error", async () => {
    answer(
      'GET /api/files/list?path=%2Fgone&offset=0',
      error(404, 'DIR_NOT_FOUND', 'That folder does not exist.'),
    )
    const e = await listDir('local', '/gone').catch((x: unknown) => x)
    expect(e).toBeInstanceOf(ApiError)
    expect((e as ApiError).code).toBe('DIR_NOT_FOUND')
  })

  async function settledAfter(p: Promise<unknown>, ms: number): Promise<boolean> {
    let settled = false
    p.then(
      () => (settled = true),
      () => (settled = true),
    )
    await vi.advanceTimersByTimeAsync(ms)
    return settled
  }

  it('waits longer for another machine', async () => {
    vi.useFakeTimers()
    session.phase = 'ready'
    answer('GET /api/files/list?path=%2F&offset=0', 'pending')
    const here = listDir('local', '/')
    here.catch(() => {})
    expect(await settledAfter(here, 9_999)).toBe(false)
    expect(await settledAfter(here, 1)).toBe(true)

    answer('GET /api/machines/m1/api/files/list?path=%2F&offset=0', 'pending')
    const there = listDir('m1', '/')
    there.catch(() => {})
    expect(await settledAfter(there, 39_999)).toBe(false)
    expect(await settledAfter(there, 1)).toBe(true)
    const e = await there.catch((x: unknown) => x)
    expect((e as ApiError).code).toBe('MACHINE_UNREACHABLE')
  })
})

describe('statPaths', () => {
  /** Answers every stat request with each of its paths as a file, and returns the bodies. */
  function answerStats(prefix = '') {
    const bodies: { paths: string[]; probe?: boolean }[] = []
    vi.mocked(globalThis.fetch).mockImplementation((input, init = {}) => {
      const path = String(input)
      if (path === `${prefix}/api/files/stat`) {
        const body = JSON.parse(init.body as string) as { paths: string[]; probe?: boolean }
        bodies.push(body)
        answer(`POST ${path}`, {
          status: 200,
          body: { items: body.paths.map((p) => ({ path: p, kind: 'file' })) },
        })
      }
      return fakeFetch(path, init)
    })
    return bodies
  }

  it('sends at most 200 paths at a time, in order', async () => {
    const bodies = answerStats()
    const all = Array.from({ length: 450 }, (_, i) => `/p${i}`)
    const items = await statPaths('local', all)
    expect(bodies.map((b) => b.paths.length)).toEqual([200, 200, 50])
    expect(items.map((i) => i.path)).toEqual(all)
    expect(bodies.every((b) => !('probe' in b))).toBe(true)
  })

  it('keeps each body within 48 KiB', async () => {
    const bodies = answerStats('/api/machines/m1')
    // 6000 characters of two bytes each: 4 to a request at most.
    const all = Array.from({ length: 10 }, (_, i) => `/${i}${'é'.repeat(5998)}`)
    const items = await statPaths('m1', all, { probe: true })
    expect(bodies.length).toBeGreaterThan(1)
    for (const b of bodies) {
      expect(new TextEncoder().encode(JSON.stringify(b)).length).toBeLessThanOrEqual(49152)
      expect(b.probe).toBe(true)
    }
    expect(items.map((i) => i.path)).toEqual(all)
  })

  it('asks nothing for no paths', async () => {
    expect(await statPaths('local', [])).toEqual([])
    expect(calls).toEqual([])
  })
})

describe('readChunk', () => {
  it('reads the bytes and what the headers say', async () => {
    const raw = new Uint8Array([0xa4, 0xa4, 0, 0xff, 1, 2, 3, 4, 5, 6])
    answer('GET /api/machines/m1/api/files/content?path=%2Fx.txt&offset=0', {
      status: 200,
      raw,
      headers: {
        'X-File-Size': '10',
        'X-File-Mtime': '5',
        'X-File-Kind': 'text',
        'X-File-Encoding': 'big5',
      },
    })
    expect(await readChunk('m1', '/x.txt', 0)).toEqual({
      bytes: raw,
      size: 10,
      mtime: 5,
      kind: 'text',
      encoding: 'big5',
    })
  })

  it('says an empty file is empty', async () => {
    answer('GET /api/files/content?path=%2Fe&offset=0', {
      status: 200,
      raw: new Uint8Array(),
      headers: { 'X-File-Size': '0', 'X-File-Mtime': '7', 'X-File-Kind': 'text' },
    })
    const chunk = await readChunk('local', '/e', 0)
    expect(chunk.kind).toBe('empty')
    expect(chunk.size).toBe(0)
  })

  it('leaves the kind to the first piece', async () => {
    answer('GET /api/files/content?path=%2Fx&offset=1048576', {
      status: 200,
      raw: new Uint8Array([1]),
      headers: { 'X-File-Size': '2000000', 'X-File-Mtime': '7' },
    })
    const chunk = await readChunk('local', '/x', 1048576)
    expect(chunk).toEqual({ bytes: new Uint8Array([1]), size: 2000000, mtime: 7 })
    expect('kind' in chunk).toBe(false)
    expect('encoding' in chunk).toBe(false)
  })
})

describe('addresses', () => {
  it('encode the path', () => {
    expect(rawUrl('local', '/a#b?.txt')).toBe('/api/files/raw?path=%2Fa%23b%3F.txt')
    expect(rawUrl('m1', '/x')).toBe('/api/machines/m1/api/files/raw?path=%2Fx')
    expect(downloadUrl('m1', '/x')).toBe('/api/machines/m1/api/files/download?path=%2Fx')
  })
})

describe('tokens and links', () => {
  it('asks this machine for a preview token, whatever machine has the file', async () => {
    const token = { token: 't', url: '/files-view/t/i.html', expiresIn: 300 }
    answer('POST /api/files/view-token', { status: 200, body: token })
    expect(await viewToken('m1', '/r/i.html')).toEqual(token)
    expect(calls[0].body).toBe(JSON.stringify({ machine: 'm1', path: '/r/i.html' }))

    answer('POST /api/files/view-token/renew', { status: 204 })
    await renewViewToken('t')
    expect(calls[1]).toMatchObject({
      path: '/api/files/view-token/renew',
      body: JSON.stringify({ token: 't' }),
    })
    answer('POST /api/files/view-token/renew', error(404, 'VIEW_TOKEN_GONE', 'Gone.'))
    const e = await renewViewToken('t').catch((x: unknown) => x)
    expect(e).toBeInstanceOf(ApiError)
    expect((e as ApiError).code).toBe('VIEW_TOKEN_GONE')
  })

  it('encodes and resolves file links on this machine', async () => {
    answer('POST /api/files/link', { status: 200, body: { code: 'abc_-' } })
    expect(await encodeFileLink('89', '/home/wc/plan.md')).toBe('abc_-')
    expect(calls[0].body).toBe(JSON.stringify({ machine: '89', path: '/home/wc/plan.md' }))
    answer('POST /api/files/link/resolve', {
      status: 200,
      body: { machine: '89', path: '/home/wc/plan.md' },
    })
    expect(await resolveFileLink('abc_-')).toEqual({ machine: '89', path: '/home/wc/plan.md' })
    expect(calls[1].body).toBe(JSON.stringify({ code: 'abc_-' }))
    answer('POST /api/files/link/resolve', error(404, 'LINK_GONE', 'This link no longer works.'))
    const e = await resolveFileLink('zzz').catch((x: unknown) => x)
    expect((e as ApiError).code).toBe('LINK_GONE')
    expect(paths().every((p) => !p.includes('/api/machines/'))).toBe(true)
  })
})

describe('filesSupport', () => {
  it('follows the machine list', () => {
    machinesState.list = [
      machine('ok', { features: ['files'] }),
      machine('old'),
      machine('none', { features: [] }),
      machine('off', { state: 'offline', features: ['files'] }),
      machine('busy', { state: 'connecting', features: ['files'] }),
      machine('api', { compatible: false, features: ['files'] }),
    ]
    expect(filesSupport('local')).toBe('ok')
    expect(filesSupport('ok')).toBe('ok')
    expect(filesSupport('old')).toBe('outdated')
    expect(filesSupport('none')).toBe('outdated')
    expect(filesSupport('off')).toBe('offline')
    expect(filesSupport('busy')).toBe('offline')
    expect(filesSupport('api')).toBe('offline')
    expect(filesSupport('gone')).toBe('offline')
  })

  it('takes the features a machine.state event brings', async () => {
    session.phase = 'ready'
    session.signedIn = true
    answer('GET /api/machines', {
      status: 200,
      body: { machines: [machine('a')], configHosts: [] },
    })
    answer('GET /api/machines/a/api/sessions', {
      status: 200,
      body: { sessions: [], seq: 0, run: 'R-a' },
    })
    answer('GET /api/machines/a/api/agents', { status: 200, body: { agents: [] } })
    answer('GET /api/machines/a/api/quotas', { status: 200, body: { seq: 0, quotas: [] } })
    await startSessions()
    lastSocket().serverOpen()
    lastSocket().serverSend({
      machine: 'local',
      seq: 0,
      type: 'hello',
      session: null,
      data: { run: 'R0', machines: { a: 'R-a' } },
    })
    for (let i = 0; i < 5; i++) await flushPromises()
    expect(filesSupport('a')).toBe('outdated')
    lastSocket().serverSend({
      machine: 'local',
      seq: 1,
      type: 'machine.state',
      session: null,
      data: { ...machine('a'), features: ['files'] },
    })
    expect(filesSupport('a')).toBe('ok')
  })
})
