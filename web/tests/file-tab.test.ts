// A file's tab (PRD-37 C6): what it shows while loading, for an empty file, one that cannot be
// shown or read, one gone and back, a machine offline or too old; the version its viewer gets
// when the file changes; what it keeps while another tab is shown, and forgets on locking.
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { defineComponent, h } from 'vue'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import type { MachineView } from '../src/api'
import FileTab from '../src/components/files/FileTab.vue'
import { startEvents } from '../src/events'
import { downloadUrl } from '../src/files/api'
import { fileTabEntry, isKept, resetFileTabs } from '../src/files/fileTabs'
import { registerViewer, viewersSnapshotForTest, type ViewerProps } from '../src/files/viewers'
import { lockNow } from '../src/lock'
import { machinesState } from '../src/machines'
import { closeTab, tabKey, tabs } from '../src/workspace/tabs'
import {
  answer,
  calls,
  error,
  lastSocket,
  later,
  open,
  router,
  sessionOf,
  settle,
  state,
  useFakeCore,
  wrapper,
} from './harness'

useFakeCore()

const mounted: VueWrapper[] = []

beforeEach(() => {
  resetFileTabs()
})

afterEach(() => {
  for (const w of mounted.splice(0)) w.unmount()
})

/** Lets every answer queued so far arrive, without a router (`settle` needs the app's). */
async function flush() {
  for (let i = 0; i < 10; i++) await flushPromises()
}

const base = (m: string) => (m === 'local' ? '' : `/api/machines/${m}`)
const contentKey = (path: string, offset = 0, m = 'local') =>
  `GET ${base(m)}/api/files/content?path=${encodeURIComponent(path)}&offset=${offset}`
const contentCalls = (path: string, offset = 0, m = 'local') =>
  calls.filter((c) => `${c.method} ${c.path}` === contentKey(path, offset, m))

type FileOpts = { size?: number; mtime?: number; kind?: 'text' | 'binary'; encoding?: string }

/** The core's answer to the first piece of a file holding `body`. */
function piece(body: string | Uint8Array, opts: FileOpts = {}) {
  const raw = typeof body === 'string' ? new TextEncoder().encode(body) : body
  const size = opts.size ?? raw.length
  const headers: Record<string, string> = {
    'X-File-Size': String(size),
    'X-File-Mtime': String(opts.mtime ?? 1),
  }
  if (size > 0) {
    headers['X-File-Kind'] = opts.kind ?? 'text'
    headers['X-File-Encoding'] = opts.encoding ?? 'utf-8'
  }
  return { status: 200, headers, raw }
}

const statOf = (path: string, size: number, mtime: number, kind: 'file' | 'missing' | 'dir' = 'file') => ({
  status: 200,
  body: { items: [kind === 'file' ? { path, kind, size, mtime } : { path, kind }] },
})

/** Answers the watch, and the stats with `stat` (the file as the first piece says, by default). */
function watched(path: string, m = 'local', stat = statOf(path, 0, 1)) {
  answer(`POST ${base(m)}/api/files/watch`, {
    status: 200,
    body: { lease: 'L1', watching: [path], fallback: [] },
  })
  answer(`POST ${base(m)}/api/files/stat`, stat)
}

/** A file holding `body`, read and watched. */
function serve(path: string, body: string | Uint8Array, opts: FileOpts = {}, m = 'local') {
  const p = piece(body, opts)
  answer(contentKey(path, 0, m), p)
  watched(path, m, statOf(path, Number(p.headers['X-File-Size']), opts.mtime ?? 1))
}

function mountTab(path = '/w/a.txt', machine = 'local', line?: number) {
  const w = mount(FileTab, { props: { machine, path, line }, attachTo: document.body })
  mounted.push(w)
  return w
}

const box = (over: Partial<MachineView> = {}): MachineView => ({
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
  features: ['files'],
  ...over,
})

/** The local event socket, open, for `files.changed`. */
function openEvents() {
  startEvents(0, 'R0')
  lastSocket().serverOpen()
  lastSocket().serverSend({ machine: 'local', seq: 0, type: 'hello', session: null, data: { run: 'R0' } })
}

let seq = 0
function filesChanged(path: string) {
  lastSocket().serverSend({
    machine: 'local',
    seq: ++seq,
    type: 'files.changed',
    session: null,
    data: { paths: [path] },
  })
}

describe('a file tab', () => {
  it('shows Loading… then the text viewer with the first piece, read once (V3)', async () => {
    const reply = later()
    answer(contentKey('/w/a.txt'), reply.reply)
    watched('/w/a.txt', 'local', statOf('/w/a.txt', 12, 1))
    const w = mountTab()
    await flush()
    expect(w.get('[data-test=file-loading]').text()).toBe('Loading…')
    reply.give(piece('first line\nx'))
    await flush()
    expect(w.find('[data-test=file-loading]').exists()).toBe(false)
    expect(w.find('[data-test=text-viewer]').exists()).toBe(true)
    expect(w.get('[data-test=text-code]').text()).toContain('first line')
    expect(contentCalls('/w/a.txt')).toHaveLength(1)
  })

  it('says an empty file is empty, with no viewer (V4)', async () => {
    serve('/w/a.txt', '')
    const w = mountTab()
    await flush()
    expect(w.get('[data-test=file-empty]').text()).toBe('This file is empty.')
    expect(w.find('[data-test=text-viewer]').exists()).toBe(false)
  })

  it('offers anything else for download (V4)', async () => {
    serve('/w/b.bin', new Uint8Array(2048), { kind: 'binary' })
    const w = mountTab('/w/b.bin')
    await flush()
    const other = w.get('[data-test=other-viewer]')
    expect(other.text()).toContain('No preview for this file.')
    expect(other.get('[data-test=file-name]').text()).toBe('b.bin')
    expect(other.get('[data-test=file-size]').text()).toBe('2.0 KB')
    const link = other.get('[data-test=file-download]')
    expect(link.text()).toBe('Download')
    expect(link.attributes('href')).toBe(downloadUrl('local', '/w/b.bin'))
    expect(link.attributes()).toHaveProperty('download')

    serve('/w/a.heic', new Uint8Array([0, 1, 2]), { kind: 'binary' })
    const heic = mountTab('/w/a.heic')
    await flush()
    expect(heic.find('[data-test=other-viewer]').exists()).toBe(true)
  })

  it("says why a file can't be read (V5)", async () => {
    const cases: [ReturnType<typeof error>, string][] = [
      [error(404, 'FILE_NOT_FOUND', 'That file does not exist.'), 'That file does not exist.'],
      [error(400, 'NOT_A_FILE', 'That is not a file.'), 'That is not a file.'],
      [error(400, 'FILE_UNREADABLE', 'Cannot read this file.'), 'Cannot read this file.'],
    ]
    for (const [reply, text] of cases) {
      resetFileTabs()
      answer(contentKey('/w/a.txt'), reply)
      watched('/w/a.txt', 'local', statOf('/w/a.txt', 0, 0, 'missing'))
      const w = mountTab()
      await flush()
      expect(w.get('[data-test=file-error]').text()).toBe(text)
      expect(w.find('[data-test=file-retry]').exists()).toBe(false)
      expect(w.find('[data-test=file-loading]').exists()).toBe(false)
      w.unmount()
      mounted.pop()
    }
  })

  it('offers Retry for any other failure, and a body cut off (V5)', async () => {
    const cut = () =>
      new ReadableStream<Uint8Array>({
        start(c) {
          c.enqueue(new Uint8Array([0x61]))
          c.error(new Error('cut'))
        },
      })
    answer(
      contentKey('/w/a.txt'),
      error(400, 'BAD_REQUEST', 'x'),
      { status: 200, headers: { 'X-File-Size': '5', 'X-File-Mtime': '1', 'X-File-Kind': 'text' }, raw: cut() },
      piece('hello'),
    )
    watched('/w/a.txt', 'local', statOf('/w/a.txt', 5, 1))
    const w = mountTab()
    await flush()
    expect(w.get('[data-test=file-error]').text()).toBe('Cannot read this file.')
    await w.get('[data-test=file-retry]').trigger('click')
    await flush()
    expect(contentCalls('/w/a.txt')).toHaveLength(2)
    expect(w.get('[data-test=file-error]').text()).toBe('Cannot read this file.')
    await w.get('[data-test=file-retry]').trigger('click')
    await flush()
    expect(w.get('[data-test=text-code]').text()).toBe('hello')
    expect(document.body.textContent).not.toContain("Can't reach")
  })

  it("a forward that timed out is not offline and is not tried again by itself (V28)", async () => {
    machinesState.list = [box()]
    answer(contentKey('/w/a.txt', 0, 'm1'), { status: 502 }, piece('hello'))
    watched('/w/a.txt', 'm1', statOf('/w/a.txt', 5, 1))
    const w = mountTab('/w/a.txt', 'm1')
    await flush()
    expect(w.get('[data-test=file-error]').text()).toBe('Cannot read this file.')
    expect(w.find('[data-test=file-retry]').exists()).toBe(true)
    expect(w.find('[data-test=file-offline]').exists()).toBe(false)
    // The watch's first stat came meanwhile.
    expect(calls.some((c) => c.path === '/api/machines/m1/api/files/stat')).toBe(true)
    expect(contentCalls('/w/a.txt', 0, 'm1')).toHaveLength(1)
    await w.get('[data-test=file-retry]').trigger('click')
    await flush()
    expect(contentCalls('/w/a.txt', 0, 'm1')).toHaveLength(2)
    expect(w.get('[data-test=text-code]').text()).toBe('hello')
  })

  it('a forward timing out keeps the content shown, with no offline notice (V28)', async () => {
    openEvents()
    serve('/w/a.txt', 'hello')
    const w = mountTab()
    await flush()
    // Gone and back, read again: that read times out.
    answer('POST /api/files/stat', statOf('/w/a.txt', 0, 0, 'missing'))
    filesChanged('/w/a.txt')
    await flush()
    answer(contentKey('/w/a.txt'), error(502, 'MACHINE_UNREACHABLE', 'x'))
    answer('POST /api/files/stat', statOf('/w/a.txt', 5, 2))
    filesChanged('/w/a.txt')
    await flush()
    expect(w.get('[data-test=text-code]').text()).toBe('hello')
    expect(w.find('[data-test=file-offline]').exists()).toBe(false)
    expect(w.find('[data-test=file-error]').exists()).toBe(false)
  })

  it('says a file is gone, keeping what it showed, and comes back with it (V6)', async () => {
    openEvents()
    serve('/w/a.txt', 'hello')
    const w = mountTab()
    await flush()
    answer('POST /api/files/stat', statOf('/w/a.txt', 0, 0, 'missing'))
    filesChanged('/w/a.txt')
    await flush()
    const notice = w.get('[data-test=file-gone]')
    expect(notice.text()).toBe('This file is no longer here.')
    expect(notice.attributes('role')).toBe('status')
    expect(w.get('[data-test=text-code]').text()).toBe('hello')
    expect(w.find('[data-gone]').exists()).toBe(true)

    answer(contentKey('/w/a.txt'), piece('again', { mtime: 2 }))
    answer('POST /api/files/stat', statOf('/w/a.txt', 5, 2))
    const before = contentCalls('/w/a.txt').length
    filesChanged('/w/a.txt')
    await flush()
    expect(w.find('[data-test=file-gone]').exists()).toBe(false)
    expect(w.find('[data-gone]').exists()).toBe(false)
    expect(contentCalls('/w/a.txt').length).toBeGreaterThan(before)
    expect(w.get('[data-test=text-code]').text()).toBe('again')
  })

  it('a file not there at first loads once it is (V6)', async () => {
    openEvents()
    answer(contentKey('/w/a.txt'), error(404, 'FILE_NOT_FOUND', 'That file does not exist.'))
    watched('/w/a.txt', 'local', statOf('/w/a.txt', 0, 0, 'missing'))
    const w = mountTab()
    await flush()
    expect(w.get('[data-test=file-error]').text()).toBe('That file does not exist.')
    answer(contentKey('/w/a.txt'), piece('here'))
    answer('POST /api/files/stat', statOf('/w/a.txt', 4, 1))
    filesChanged('/w/a.txt')
    await flush()
    expect(w.get('[data-test=text-code]').text()).toBe('here')
  })

  describe('a change (V7)', () => {
    let restore: () => void
    const VersionOnly = defineComponent({
      props: ['machine', 'path', 'line', 'version'],
      setup: (p: ViewerProps) => () => h('div', { 'data-test': 'version' }, String(p.version)),
    })

    beforeEach(() => {
      restore = viewersSnapshotForTest()
      registerViewer('text', VersionOnly)
    })
    afterEach(() => restore())

    it("gives the viewer a new version when the file's time or size changed", async () => {
      openEvents()
      serve('/w/a.txt', 'hello', { mtime: 1 })
      const w = mountTab()
      await flush()
      const version = () => w.get('[data-test=version]').text()
      // The watch's first stat is the same as the piece read.
      expect(version()).toBe('0')
      answer('POST /api/files/stat', statOf('/w/a.txt', 5, 2))
      filesChanged('/w/a.txt')
      await flush()
      expect(version()).toBe('1')
      answer('POST /api/files/stat', statOf('/w/a.txt', 7, 2))
      filesChanged('/w/a.txt')
      await flush()
      expect(version()).toBe('2')
      // The same again: nothing.
      filesChanged('/w/a.txt')
      await flush()
      expect(version()).toBe('2')
      expect(contentCalls('/w/a.txt')).toHaveLength(1)
    })

    it('an empty file that gets content is read again and shown by its viewer', async () => {
      openEvents()
      serve('/w/a.txt', '')
      const w = mountTab()
      await flush()
      expect(w.find('[data-test=file-empty]').exists()).toBe(true)
      answer(contentKey('/w/a.txt'), piece('now'))
      answer('POST /api/files/stat', statOf('/w/a.txt', 3, 2))
      filesChanged('/w/a.txt')
      await flush()
      expect(contentCalls('/w/a.txt')).toHaveLength(2)
      expect(w.find('[data-test=file-empty]').exists()).toBe(false)
      expect(w.get('[data-test=version]').text()).toBe('0')
    })
  })

  describe('another machine', () => {
    it('offline: keeps what it showed, greyed, with a notice; back: up to date (V8)', async () => {
      machinesState.list = [box()]
      serve('/w/a.txt', 'hello', { mtime: 1 }, 'm1')
      const w = mountTab('/w/a.txt', 'm1')
      await flush()
      expect(w.get('[data-test=text-code]').text()).toBe('hello')

      machinesState.list[0]!.state = 'offline'
      await flush()
      const notice = w.get('[data-test=file-offline]')
      expect(notice.text()).toBe('box is offline. This may be out of date.')
      expect(notice.attributes('role')).toBe('status')
      expect(w.get('[data-test=text-code]').text()).toBe('hello')
      expect(w.find('[data-stale]').exists()).toBe(true)

      // Changed while offline: the stat once back says so.
      answer(contentKey('/w/a.txt', 0, 'm1'), piece('changed', { mtime: 2 }))
      answer('POST /api/machines/m1/api/files/stat', statOf('/w/a.txt', 7, 2))
      machinesState.list[0]!.state = 'connected'
      await flush()
      expect(w.find('[data-test=file-offline]').exists()).toBe(false)
      expect(w.find('[data-stale]').exists()).toBe(false)
      expect(w.get('[data-test=text-code]').text()).toBe('changed')
    })

    it('offline from the start: only says so, and reads once connected (V8)', async () => {
      machinesState.list = [box({ state: 'offline' })]
      serve('/w/a.txt', 'hello', {}, 'm1')
      const w = mountTab('/w/a.txt', 'm1')
      await flush()
      expect(w.get('[data-test=file-offline]').text()).toBe('box is offline.')
      expect(w.find('[data-test=text-viewer]').exists()).toBe(false)
      expect(contentCalls('/w/a.txt', 0, 'm1')).toHaveLength(0)
      machinesState.list[0]!.state = 'connected'
      await flush()
      expect(w.get('[data-test=text-code]').text()).toBe('hello')
      expect(contentCalls('/w/a.txt', 0, 'm1')).toHaveLength(1)
    })

    it('a Hub without files says to update it, asking nothing (V9)', async () => {
      machinesState.list = [box({ features: undefined, remoteVersion: '0.7.0' })]
      const w = mountTab('/w/a.txt', 'm1')
      await flush()
      expect(w.get('[data-test=file-outdated]').text()).toBe(
        'box runs Hub 0.7.0. Update it in Machines to browse its files.',
      )
      expect(w.find('button').exists()).toBe(false)
      expect(calls.filter((c) => c.path.startsWith('/api/machines/m1'))).toEqual([])
    })

    it('NOT_FOUND when reading says the same (V9)', async () => {
      machinesState.list = [box({ remoteVersion: '0.7.0' })]
      answer(contentKey('/w/a.txt', 0, 'm1'), error(404, 'NOT_FOUND', 'Not found'))
      watched('/w/a.txt', 'm1')
      const w = mountTab('/w/a.txt', 'm1')
      await flush()
      expect(w.get('[data-test=file-outdated]').text()).toBe(
        'box runs Hub 0.7.0. Update it in Machines to browse its files.',
      )
    })

    it("a Hub whose version doesn't match says so (V9)", async () => {
      machinesState.list = [box({ compatible: false })]
      const w = mountTab('/w/a.txt', 'm1')
      await flush()
      expect(w.get('[data-test=file-incompatible]').text()).toBe(
        "This machine's Alweice Hub version doesn't match this one.",
      )
      expect(contentCalls('/w/a.txt', 0, 'm1')).toHaveLength(0)
    })
  })

  it('the notices sit outside what scrolls (V24)', async () => {
    openEvents()
    machinesState.list = [box()]
    serve('/w/a.txt', 'hello', {}, 'm1')
    const w = mountTab('/w/a.txt', 'm1')
    await flush()
    machinesState.list[0]!.state = 'offline'
    await flush()
    const scroll = w.get('[data-test=text-scroll]').element
    expect(scroll.contains(w.get('[data-test=file-offline]').element)).toBe(false)

    serve('/w/b.txt', 'hello')
    const local = mountTab('/w/b.txt')
    await flush()
    answer('POST /api/files/stat', statOf('/w/b.txt', 0, 0, 'missing'))
    filesChanged('/w/b.txt')
    await flush()
    const localScroll = local.get('[data-test=text-scroll]').element
    expect(localScroll.contains(local.get('[data-test=file-gone]').element)).toBe(false)
  })
})

describe('a file tab among the tabs', () => {
  const tab = { kind: 'file' as const, machine: 'local', path: '/w/a.txt' }
  const path = () => router.currentRoute.value.fullPath

  async function signedInOnFile() {
    answer('GET /api/auth/state', state(true, true))
    answer('GET /api/sessions', { status: 200, body: { sessions: [sessionOf('S1')], seq: 0, run: 'R' } })
    answer('GET /api/sessions/S1/items', 'pending')
    answer('POST /api/files/link/resolve', { status: 200, body: { machine: 'local', path: '/w/a.txt' } })
    answer('POST /api/files/link', { status: 200, body: { code: 'c1' } })
    await open('/files/c1')
  }

  it('a late answer after leaving does no harm; coming back reads only when nothing was read (V10)', async () => {
    const reply = later()
    answer(contentKey('/w/a.txt'), reply.reply, piece('hello'))
    watched('/w/a.txt', 'local', statOf('/w/a.txt', 5, 1))
    await signedInOnFile()
    expect(wrapper.find('[data-test=file-loading]').exists()).toBe(true)
    await router.push('/sessions/S1')
    await settle()
    expect(wrapper.find('[data-test=file-tab]').exists()).toBe(false)
    reply.give(piece('late'))
    await settle()

    await router.push('/files/c1')
    await settle()
    expect(path()).toBe('/files/c1')
    expect(wrapper.get('[data-test=text-code]').text()).toBe('hello')
    expect(contentCalls('/w/a.txt')).toHaveLength(2)

    await router.push('/sessions/S1')
    await settle()
    await router.push('/files/c1')
    await settle()
    expect(wrapper.get('[data-test=text-code]').text()).toBe('hello')
    expect(contentCalls('/w/a.txt')).toHaveLength(2)

    const entry = fileTabEntry('local', '/w/a.txt')
    closeTab(tabKey(tab))
    await settle()
    expect(tabs.value.some((t) => t.kind === 'file')).toBe(false)
    expect(isKept(entry)).toBe(false)
  })

  it('locking forgets the content: unlocked, it is read again (V11)', async () => {
    serve('/w/a.txt', 'hello', { mtime: 1 })
    await signedInOnFile()
    expect(wrapper.get('[data-test=text-code]').text()).toBe('hello')
    expect(contentCalls('/w/a.txt')).toHaveLength(1)
    lockNow()
    await settle()
    answer('POST /api/unlock', { status: 204 })
    await wrapper.get('[data-test=lock-password]').setValue('pw')
    await wrapper.get('[data-test=lock-screen] form').trigger('submit')
    await settle()
    expect(path()).toBe('/files/c1')
    expect(wrapper.get('[data-test=text-code]').text()).toBe('hello')
    expect(contentCalls('/w/a.txt')).toHaveLength(2)
  })
})
