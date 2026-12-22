// The calls that read a file to edit it and save its edits (PRD-40), and the check a save carries.
import { Text } from '@codemirror/state'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { ApiError, SLOW_TIMEOUT_MS, TIMEOUT_MS, Unreachable } from '../src/api'
import { FETCH_BYTES, IDLE_MS } from '../src/files/api'
import {
  editSupport,
  readEdit,
  resetKeepalive,
  type SaveBody,
  saveEdit,
} from '../src/files/edit/api'
import { checkOf, checkOfDoc } from '../src/files/edit/check'
import { lockState } from '../src/lock'
import { machinesState } from '../src/machines'
import { session } from '../src/session'
import { box } from './file-tab-helpers'
import { answer, calls, error, FakeXhr, useFakeCore } from './harness'

useFakeCore()

beforeEach(() => {
  session.phase = 'ready'
  resetKeepalive()
  vi.stubGlobal('XMLHttpRequest', FakeXhr)
  return () => vi.useRealTimers()
})

const caught = (p: Promise<unknown>) => p.catch((e: unknown) => e)
const body = (insert: string, over: Partial<SaveBody> = {}): SaveBody => ({
  path: '/w/a b.txt',
  base: 'h1',
  encoding: 'utf-8',
  eol: 'lf',
  changes: [{ from: 0, to: 0, insert }],
  check: { length: 1, sum: 2 },
  ...over,
})
const saved = { hash: 'h2', size: 3, mtime: 4 }
const large = 'x'.repeat(FETCH_BYTES)

describe('the check', () => {
  const table: [string, number, number][] = [
    ['', 0, 2166136261],
    ['a', 1, 3826002220],
    ['a\nb', 3, 686081808],
    ['中', 1, 677484088],
    ['😀', 2, 3409036472],
    ['{\n  "port": 9000\n}\n', 19, 2397521727],
  ]
  for (const [text, length, sum] of table) {
    it(`of ${JSON.stringify(text)} is what the core counts`, () => {
      expect(checkOf([text])).toEqual({ length, sum })
      expect(checkOf(text.split(''))).toEqual({ length, sum })
      expect(checkOfDoc(Text.of(text.split('\n')))).toEqual({ length, sum })
    })
  }

  it('of a document in many pieces is that of its whole text', () => {
    const text = Array.from({ length: 5000 }, (_, i) => `line ${i} 中😀`).join('\n')
    expect(checkOfDoc(Text.of(text.split('\n')))).toEqual(checkOf([text]))
  })
})

describe('whether files can be edited', () => {
  it('always here; on another machine once its Hub can', () => {
    expect(editSupport('local')).toBe('ok')
    machinesState.list = [box({ features: ['files', 'files-edit'] })]
    expect(editSupport('m1')).toBe('ok')
    machinesState.list = [box({ features: ['files', 'files-manage'] })]
    expect(editSupport('m1')).toBe('outdated')
    machinesState.list = [box({ features: ['files', 'files-edit'], state: 'offline' })]
    expect(editSupport('m1')).toBe('offline')
  })
})

describe('reading', () => {
  it('asks only for what it is given', async () => {
    const got = { hash: 'h1', text: 'x' }
    answer('GET /api/files/edit?path=%2Fw%2Fa%20b.txt', { status: 200, body: got })
    expect(await readEdit('local', '/w/a b.txt')).toEqual(got)
    const query = '?path=%2Fw%2Fa&encoding=big5&known=h1&editing=1'
    answer(`GET /api/machines/m1/api/files/edit${query}`, { status: 200, body: { same: true } })
    expect(
      await readEdit('m1', '/w/a', { encoding: 'big5', known: 'h1', editing: true }),
    ).toEqual({ same: true })
  })

  it('keeps the page when nothing answers, and the reason of an error', async () => {
    const key = 'GET /api/files/edit?path=%2Fa'
    answer(key, 'network-error', { status: 500 }, error(500, 'FAILED', 'm'), {
      status: 200,
      raw: new TextEncoder().encode('{"text":"cut'),
    })
    expect(await caught(readEdit('local', '/a'))).toBeInstanceOf(Unreachable)
    expect(await caught(readEdit('local', '/a'))).toBeInstanceOf(Unreachable)
    expect(await caught(readEdit('local', '/a'))).toMatchObject({ code: 'FAILED' })
    expect(await caught(readEdit('local', '/a'))).toBeInstanceOf(Unreachable)
    answer('GET /api/machines/m1/api/files/edit?path=%2Fa', 'network-error')
    expect(await caught(readEdit('m1', '/a'))).toMatchObject({ code: 'MACHINE_UNREACHABLE' })
    expect(session.phase).toBe('ready')
  })

  for (const [m, base, ms] of [
    ['local', '', TIMEOUT_MS],
    ['m1', '/api/machines/m1', SLOW_TIMEOUT_MS],
  ] as const) {
    it(`waits ${ms} ms for an answer of ${m}`, async () => {
      vi.useFakeTimers()
      answer(`GET ${base}/api/files/edit?path=%2Fa`, 'pending')
      const seen = vi.fn()
      void readEdit(m, '/a').catch(seen)
      await vi.advanceTimersByTimeAsync(ms - 1)
      expect(seen).not.toHaveBeenCalled()
      await vi.advanceTimersByTimeAsync(1)
      expect(seen).toHaveBeenCalled()
    })
  }
})

describe('saving', () => {
  it('up to 60 KB goes with fetch, as an upload', async () => {
    answer('PUT /api/machines/m1/api/files/edit', { status: 200, body: saved })
    const room = FETCH_BYTES - JSON.stringify(body('')).length
    // Counted in bytes: each of these characters takes three.
    const b = body('中'.repeat(Math.floor(room / 3)) + 'x'.repeat(room % 3))
    expect(await saveEdit('m1', b)).toEqual(saved)
    expect(calls.at(-1)).toMatchObject({
      headers: { 'Content-Type': 'application/octet-stream', 'X-Alweice-Upload': '1' },
      body: JSON.stringify(b),
    })
    expect(FakeXhr.all).toHaveLength(0)

    const more = body(b.changes[0]!.insert + 'x')
    const done = saveEdit('m1', more)
    expect(FakeXhr.last()).toMatchObject({
      method: 'PUT',
      url: '/api/machines/m1/api/files/edit',
      headers: { 'Content-Type': 'application/octet-stream', 'X-Alweice-Upload': '1' },
      body: JSON.stringify(more),
    })
    FakeXhr.last().respond(200, saved)
    expect(await done).toEqual(saved)
  })

  it('an error keeps its reason, and the page stays', async () => {
    answer(
      'PUT /api/files/edit',
      error(507, 'DISK_FULL', 'm'),
      { status: 400, body: { error: { code: 'UNENCODABLE', message: 'm', detail: '😀' } } },
      'network-error',
    )
    expect(await caught(saveEdit('local', body('x')))).toMatchObject({ code: 'DISK_FULL' })
    expect(await caught(saveEdit('local', body('x')))).toMatchObject({ detail: '😀' })
    expect(await caught(saveEdit('local', body('x')))).toBeInstanceOf(Unreachable)
    expect(session.phase).toBe('ready')
  })

  it('a large one that fails says the same as a small one', async () => {
    let done = caught(saveEdit('local', body(large)))
    FakeXhr.last().respond(507, { error: { code: 'DISK_FULL', message: 'm' } })
    expect(await done).toMatchObject({ status: 507, code: 'DISK_FULL' })
    done = caught(saveEdit('local', body(large)))
    FakeXhr.last().fail()
    expect(await done).toBeInstanceOf(Unreachable)
    done = caught(saveEdit('m1', body(large)))
    FakeXhr.last().respond(502)
    expect(await done).toMatchObject({ code: 'MACHINE_UNREACHABLE' })
    expect(session.phase).toBe('ready')
    session.signedIn = true
    done = caught(saveEdit('local', body(large)))
    FakeXhr.last().respond(423, { error: { code: 'LOCKED', message: 'm' } })
    expect(await done).toBeInstanceOf(ApiError)
    expect(lockState.locked).toBe(true)
  })

  it('a large one may take as long as something goes on', async () => {
    vi.useFakeTimers()
    const done = saveEdit('local', body(large))
    const xhr = FakeXhr.last()
    for (let i = 1; i <= 10; i++) {
      await vi.advanceTimersByTimeAsync(IDLE_MS - 1)
      xhr.progress(i, 10)
    }
    await vi.advanceTimersByTimeAsync(IDLE_MS - 1)
    xhr.respond(200, saved)
    expect(await done).toEqual(saved)
    expect(vi.getTimerCount()).toBe(0)
  })

  it('a large one with 60 seconds of nothing got no answer', async () => {
    vi.useFakeTimers()
    for (const sent of [false, true]) {
      const done = caught(saveEdit('local', body(large)))
      const xhr = FakeXhr.last()
      if (sent) xhr.progress(10, 10)
      await vi.advanceTimersByTimeAsync(IDLE_MS - 1)
      expect(xhr.aborted).toBe(false)
      await vi.advanceTimersByTimeAsync(1)
      expect(xhr.aborted).toBe(true)
      expect(await done).toBeInstanceOf(Unreachable)
    }
  })
})
