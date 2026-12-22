// A file the tests of editing (PRD-40) share. Unlike the answers a test queues, it has a state: a
// save really changes it, and one made to other content is refused, as the core does. It answers
// every route a file's tab asks for; anything else goes to the `fetch` that was there.
import { vi } from 'vitest'
import { checkOf } from '../src/files/edit/check'
import type { SaveBody } from '../src/files/edit/api'
import type { EditDoc } from '../src/files/edit/edits'
import { calls } from './harness'

export interface FakeFile {
  text: string
  encoding: string
  eol: 'lf' | 'crlf'
  bom: boolean
  writable: boolean
  lock: 'hub' | 'trash' | null
  readable: boolean
  /** The same content always has the same hash. */
  readonly hash: string
  readonly size: number
  readonly there: boolean
  /** Someone else changed the content. */
  set(text: string): void
  /** Only its time changes. */
  touch(): void
  remove(): void
  /** Back as it was before `remove`, its time too. */
  restore(): void
  /** It is at `path` from now on (renamed). */
  move(path: string): void
  /** Every save fails so, until `null`. */
  failSaves(code: string | null, status?: number, detail?: string): void
  failReads(code: string | null, status?: number): void
  /** No answer comes to a save: the file is not written, or it is. */
  loseSaves(how: 'unwritten' | 'written' | null): void
  loseReads(on: boolean): void
  /** Saves wait, unwritten, until the function returned is called. */
  holdSaves(): () => void
  holdReads(): () => void
  /** The body of every save received, oldest first. */
  readonly saves: unknown[]
  /** The query of every read to edit, oldest first. */
  readonly reads: Record<string, string>[]
}

const MIB = 1024 * 1024
let files = new Map<string, FakeFile & { answer: Answerer }>()
let installed: typeof fetch | null = null
let before: typeof fetch
let clock = 1_000

type Reply = { status: number; body: unknown } | 'network-error'
type Answerer = (method: string, query: URLSearchParams, body: string) => Promise<Reply>

const failure = (status: number, code: string, detail?: string): Reply => ({
  status,
  body: { error: { code, message: code, ...(detail === undefined ? {} : { detail }) } },
})
const keyOf = (m: string, path: string) => `${m}\u0000${path}`
const bytesIn = (text: string) => new TextEncoder().encode(text).length

const PATH = /^(?:\/api\/machines\/([^/]+))?\/api\/files\/(edit|watch|stat|content)(?:\?(.*))?$/

/** The answer of a fake file; `null` when the request is about none. */
function route(method: string, url: string, body: string): Promise<Reply | Response> | null {
  const [, m = 'local', what, query = ''] = PATH.exec(url) ?? []
  if (what === undefined) return null
  const params = new URLSearchParams(query)
  if (what === 'watch' || what === 'stat') {
    const { paths } = JSON.parse(body) as { paths: string[] }
    if (!paths.some((p) => files.has(keyOf(m, p)))) return null
    if (what === 'watch') {
      return Promise.resolve({
        status: 200,
        body: { lease: 'L1', watching: paths, fallback: [] },
      })
    }
    const items = paths.map((path) => {
      const f = files.get(keyOf(m, path)) as (FakeFile & { mtime: number }) | undefined
      if (!f) return { path, kind: 'dir', mtime: 1 }
      if (!f.there) return { path, kind: 'missing' }
      return { path, kind: 'file', size: f.size, mtime: f.mtime }
    })
    return Promise.resolve({ status: 200, body: { items } })
  }
  const path = method === 'PUT' ? (JSON.parse(body) as SaveBody).path : params.get('path')!
  const file = files.get(keyOf(m, path)) as
    | (FakeFile & { mtime: number; answer: Answerer })
    | undefined
  if (!file) return null
  if (what === 'edit') return file.answer(method, params, body)
  if (!file.there) return Promise.resolve(failure(404, 'FILE_NOT_FOUND'))
  const offset = Number(params.get('offset'))
  const bytes = new TextEncoder().encode(file.text).slice(offset, offset + MIB)
  return Promise.resolve(
    new Response(bytes, {
      status: 200,
      headers: {
        'X-File-Size': String(file.size),
        'X-File-Mtime': String(file.mtime),
        'X-File-Kind': file.text.startsWith('\0') ? 'binary' : 'text',
        'X-File-Encoding': file.encoding,
      },
    }),
  )
}

async function answered(url: string, init: RequestInit = {}): Promise<Response> {
  const method = init.method ?? 'GET'
  const reply = route(method, url, String(init.body ?? ''))
  if (reply === null) return before(url, init)
  calls.push({
    method,
    path: url,
    headers: (init.headers ?? {}) as Record<string, string>,
    body: init.body as string | undefined,
  })
  const r = await reply
  if (r === 'network-error') throw new TypeError('Failed to fetch')
  return r instanceof Response ? r : new Response(JSON.stringify(r.body), { status: r.status })
}

/** For saves too large for `fetch`. */
class FileXhr {
  private method = ''
  private url = ''
  private headers: Record<string, string> = {}
  status = 0
  statusText = ''
  responseText = ''
  onload: (() => void) | null = null
  onerror: (() => void) | null = null
  ontimeout: (() => void) | null = null
  onabort: (() => void) | null = null
  readonly upload = { onprogress: null }

  open(method: string, url: string) {
    this.method = method
    this.url = url
  }
  setRequestHeader(name: string, value: string) {
    this.headers[name] = value
  }
  abort() {
    this.onabort?.()
  }
  send(body: string) {
    calls.push({ method: this.method, path: this.url, headers: this.headers, body })
    void route(this.method, this.url, body)!.then((r) => {
      if (r === 'network-error' || r instanceof Response) return this.onerror?.()
      this.status = r.status
      this.responseText = JSON.stringify(r.body)
      this.onload?.()
    })
  }
}

/** The changes put into `text`, as the core does: each `from` and `to` is of the old text. */
function applied(text: string, body: SaveBody): string | null {
  if (body.full) return body.changes[0]!.insert
  let out = ''
  let at = 0
  for (const c of body.changes) {
    if (c.from < at || c.to < c.from || c.to > text.length) return null
    out += text.slice(at, c.from) + c.insert
    at = c.to
  }
  return out + text.slice(at)
}

/** A file at `path` of machine `m` holding `text`; call it in the test, after `useFakeCore()`. */
export function fakeFile(
  path: string,
  text: string,
  over: Partial<FakeFile> = {},
  m = 'local',
): FakeFile {
  // Each test starts with the harness's own `fetch` again.
  if (installed === null || globalThis.fetch !== installed) {
    files = new Map()
    before = globalThis.fetch
    installed = vi.fn(answered) as unknown as typeof fetch
    vi.stubGlobal('fetch', installed)
    vi.stubGlobal('XMLHttpRequest', FileXhr)
  }
  let there = true
  let fail: Reply | null = null
  let failRead: Reply | null = null
  let lose: 'unwritten' | 'written' | null = null
  let saveGate: Promise<void> | null = null
  let readGate: Promise<void> | null = null
  const saves: unknown[] = []
  const reads: Record<string, string>[] = []

  const file = {
    text,
    encoding: 'utf-8',
    eol: 'lf' as 'lf' | 'crlf',
    bom: false,
    writable: true,
    lock: null as 'hub' | 'trash' | null,
    readable: true,
    ...over,
    mtime: ++clock,
    saves,
    reads,
    get there() {
      return there
    },
    get size(): number {
      return bytesIn(this.text)
    },
    get hash(): string {
      const { length, sum } = checkOf([this.text, this.encoding, this.eol, String(this.bom)])
      return `h${sum.toString(16)}-${length}`
    },
    set(next: string) {
      this.text = next
      there = true
      this.mtime = ++clock
    },
    touch() {
      this.mtime = ++clock
    },
    remove() {
      there = false
    },
    restore() {
      there = true
    },
    move(to: string) {
      files.delete(keyOf(m, path))
      path = to
      files.set(keyOf(m, path), file)
    },
    failSaves(code: string | null, status = 400, detail?: string) {
      fail = code === null ? null : failure(status, code, detail)
    },
    failReads(code: string | null, status = 400) {
      failRead = code === null ? null : failure(status, code)
    },
    loseSaves(how: 'unwritten' | 'written' | null) {
      lose = how
    },
    loseReads(on: boolean) {
      failRead = on ? 'network-error' : null
    },
    holdSaves() {
      let open!: () => void
      saveGate = new Promise((resolve) => (open = resolve))
      return () => {
        saveGate = null
        open()
      }
    },
    holdReads() {
      let open!: () => void
      readGate = new Promise((resolve) => (open = resolve))
      return () => {
        readGate = null
        open()
      }
    },
    async answer(method: string, query: URLSearchParams, body: string): Promise<Reply> {
      if (method === 'PUT') {
        const asked = JSON.parse(body) as SaveBody
        saves.push(asked)
        if (saveGate) await saveGate
        if (lose === 'unwritten') return 'network-error'
        const reply = fail ?? file.write(asked)
        return lose === 'written' ? 'network-error' : reply
      }
      reads.push(Object.fromEntries(query))
      // What is on the disk when the core reads, not when the answer arrives.
      const reply = file.read(query)
      if (readGate) await readGate
      return reply
    },
    read(query: URLSearchParams): Reply {
      if (failRead) return failRead
      if (!there) return failure(404, 'FILE_NOT_FOUND')
      if (file.size > (query.get('editing') === '1' ? 64 : 10) * MIB) return failure(400, 'TOO_BIG')
      const { hash, size, mtime, writable, lock } = file
      const about = { hash, size, mtime, writable, lock }
      if (query.get('known') === hash) return { status: 200, body: { same: true, ...about } }
      if (file.text.startsWith('\0')) return failure(400, 'NOT_TEXT')
      const { encoding, bom, eol, readable } = file
      const as = query.get('encoding') ?? encoding
      // Read as another encoding, only what is ASCII is still itself.
      const read = as === encoding ? file.text : file.text.replace(/[^\0-\x7f]/g, '\ufffd')
      return {
        status: 200,
        body: {
          path,
          ...about,
          encoding: as,
          bom,
          eol,
          readable,
          text: read,
        },
      }
    },
    write(asked: SaveBody): Reply {
      if (file.lock) return failure(403, 'PATH_LOCKED')
      if (asked.base !== null && !there) return failure(404, 'ITEM_GONE')
      if (asked.base === null ? there : asked.base !== file.hash) return failure(409, 'CHANGED')
      const next = applied(asked.base === null ? '' : file.text, asked)
      if (next === null || /\\u[dD][89a-fA-F]/.test(JSON.stringify(next))) {
        return failure(400, 'BAD_REQUEST')
      }
      const encoding = asked.convert ?? asked.encoding
      const odd = /^utf-/.test(encoding) ? null : /\p{Emoji_Presentation}/u.exec(next)
      if (odd) return failure(400, 'UNENCODABLE', odd[0])
      const check = checkOf([next])
      if (check.length !== asked.check.length || check.sum !== asked.check.sum) {
        return failure(409, 'CHECK_FAILED')
      }
      if (asked.base === null) {
        file.eol = asked.eol
        file.bom = asked.bom!
      }
      if (asked.convert) file.bom = false
      file.encoding = encoding
      file.set(next)
      return { status: 200, body: { hash: file.hash, size: file.size, mtime: file.mtime } }
    },
  }
  files.set(keyOf(m, path), file)
  return file
}

/** The user types: `insert` in place of `from`..`to` of what the editor shows. */
export function edit(doc: EditDoc, from: number, to: number, insert: string): void {
  const tr = doc.state!.update({ changes: { from, to, insert }, userEvent: 'input.type' })
  doc.update(tr.state, tr.changes)
}

export function typeAtEnd(doc: EditDoc, text: string): void {
  const { length } = doc.state!.doc
  edit(doc, length, length, text)
}

/**
 * What is above the middle of an EditFrame, 32 px high until the function returned says otherwise
 * (`tell`: the frame hears of it at once); call it before the frame is mounted.
 */
export function fakeAbove(): (px: number, tell?: boolean) => void {
  const isAbove = (el: Element) =>
    el.parentElement?.getAttribute('data-test') === 'edit-frame' &&
    el === el.parentElement.firstElementChild
  const resized: (() => void)[] = []
  let height = 32
  vi.stubGlobal(
    'ResizeObserver',
    class {
      constructor(readonly fn: () => void) {}
      observe(el: Element) {
        if (isAbove(el)) resized.push(this.fn)
      }
      unobserve() {}
      disconnect() {}
    },
  )
  const real = Element.prototype.getBoundingClientRect
  vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) {
    return isAbove(this) ? new DOMRect(0, 0, 100, height) : real.call(this)
  })
  return (px, tell = true) => {
    height = px
    if (tell) for (const fn of resized) fn()
  }
}

/** Lets every answer on its way arrive, on a fake clock without moving it. */
export async function arrive(): Promise<void> {
  for (let i = 0; i < 10; i++) await vi.advanceTimersByTimeAsync(0)
}
