// What the file tab tests share: the core's answers for a file (its pieces, the watch, the
// stats), mounting a tab on its own, and the event socket for `files.changed`.
import { afterEach } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import type { MachineView } from '../src/api'
import { defineComponent, h, onScopeDispose } from 'vue'
import FileTab from '../src/components/files/FileTab.vue'
import TextViewer from '../src/components/files/TextViewer.vue'
import { startEvents } from '../src/events'
import { fileTabEntry } from '../src/files/fileTabs'
import { watchStat } from '../src/files/watch'
import { answer, calls, lastSocket } from './harness'

const mounted: VueWrapper[] = []

/** Unmounts every tab `mountTab` mounted, after each test of the file that calls it. */
export function unmountTabsAfterEach() {
  afterEach(() => {
    for (const w of mounted.splice(0)) w.unmount()
  })
}

/** Lets every answer queued so far arrive, without a router (`settle` needs the app's). */
export async function flush() {
  for (let i = 0; i < 30; i++) await flushPromises()
}

const base = (m: string) => (m === 'local' ? '' : `/api/machines/${m}`)
export const contentKey = (path: string, offset = 0, m = 'local') =>
  `GET ${base(m)}/api/files/content?path=${encodeURIComponent(path)}&offset=${offset}`
export const contentCalls = (path: string, offset = 0, m = 'local') =>
  calls.filter((c) => `${c.method} ${c.path}` === contentKey(path, offset, m))
/** The offsets of every piece of `path` asked for, in order. */
export const offsetsAsked = (path: string, m = 'local') =>
  calls
    .filter((c) => c.path.startsWith(`${base(m)}/api/files/content?path=${encodeURIComponent(path)}&`))
    .map((c) => Number(new URLSearchParams(c.path.split('?')[1]).get('offset')))

export type PieceOpts = {
  size?: number
  mtime?: number
  kind?: 'text' | 'binary'
  encoding?: string
  /** A piece after the first: no kind or encoding. */
  later?: boolean
}

export const bytesOf = (body: string | Uint8Array | number[]) =>
  typeof body === 'string'
    ? new TextEncoder().encode(body)
    : body instanceof Uint8Array
      ? body
      : new Uint8Array(body)

/** The core's answer for a piece of a file holding `body`. */
export function piece(body: string | Uint8Array | number[], opts: PieceOpts = {}) {
  const raw = bytesOf(body)
  const size = opts.size ?? raw.length
  const headers: Record<string, string> = {
    'X-File-Size': String(size),
    'X-File-Mtime': String(opts.mtime ?? 1),
  }
  if (size > 0 && !opts.later) {
    headers['X-File-Kind'] = opts.kind ?? 'text'
    headers['X-File-Encoding'] = opts.encoding ?? 'utf-8'
  }
  return { status: 200, headers, raw }
}

export const statOf = (
  path: string,
  size: number,
  mtime: number,
  kind: 'file' | 'missing' | 'dir' = 'file',
) => ({
  status: 200,
  body: { items: [kind === 'file' ? { path, kind, size, mtime } : { path, kind }] },
})

/** Answers the watch of `path`, and its stats with `stat`. */
export function watched(path: string, m = 'local', stat = statOf(path, 0, 1)) {
  answer(`POST ${base(m)}/api/files/watch`, {
    status: 200,
    body: { lease: 'L1', watching: [path], fallback: [] },
  })
  answer(`POST ${base(m)}/api/files/stat`, stat)
}

/** A file holding `body` (its first piece), read and watched, stat'ed as that piece says. */
export function serve(
  path: string,
  body: string | Uint8Array | number[],
  opts: PieceOpts = {},
  m = 'local',
) {
  const p = piece(body, opts)
  answer(contentKey(path, 0, m), p)
  watched(path, m, statOf(path, Number(p.headers['X-File-Size']), opts.mtime ?? 1))
}

export function mountTab(path = '/w/a.txt', machine = 'local', line?: number) {
  const w = mount(FileTab, { props: { machine, path, line }, attachTo: document.body })
  mounted.push(w)
  return w
}

/** The text viewer by itself, as `mountTab` mounts a tab; it follows its file's changes. */
export function mountTextViewer(path = '/w/a.txt', machine = 'local', line?: number) {
  const entry = fileTabEntry(machine, path)
  const Viewer = defineComponent({
    props: { line: { type: Number, default: undefined } },
    setup: (props) => {
      onScopeDispose(
        watchStat(machine, [path], (c) => {
          if (c.type !== 'changed') return
          const { size = 0, mtime = 0 } = c.item
          if (entry.mtime !== 0 && (size !== entry.size || mtime !== entry.mtime)) entry.version++
          Object.assign(entry, { size, mtime })
        }),
      )
      return () => h(TextViewer, { machine, path, line: props.line, version: entry.version })
    },
  })
  const w = mount(Viewer, { props: { line }, attachTo: document.body })
  mounted.push(w)
  return w
}

/** The core's answer for a file read to be edited. */
export const editable = (path: string, text: string, mtime = 1) => ({
  status: 200,
  body: {
    path,
    text,
    hash: `h${text.length}-${mtime}`,
    size: bytesOf(text).length,
    mtime,
    encoding: 'utf-8',
    bom: false,
    eol: 'lf',
    readable: true,
    writable: true,
    lock: null,
  },
})
/** Answers reading `path` to edit it with `text`. */
export const serveEdit = (path: string, text: string, m = 'local') =>
  answer(`GET ${base(m)}/api/files/edit?path=${encodeURIComponent(path)}`, editable(path, text))

export const box = (over: Partial<MachineView> = {}): MachineView => ({
  id: 'm1',
  name: 'box',
  target: 'wc@box',
  os: 'linux',
  state: 'connected',
  reason: null,
  actions: [],
  warnings: [],
  compatible: true,
  remoteVersion: '0.8.0',
  remoteApi: 1,
  features: ['files', 'files-edit'],
  ...over,
})

/** The local event socket, open, for `files.changed`. */
export function openEvents() {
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
export function filesChanged(path: string) {
  lastSocket().serverSend({
    machine: 'local',
    seq: ++seq,
    type: 'files.changed',
    session: null,
    data: { paths: [path] },
  })
}

/** `n` lines `line 1` … `line n`, each ending with a new line. */
export const numbered = (n: number, from = 1) =>
  Array.from({ length: n }, (_, i) => `line ${i + from}\n`).join('')
