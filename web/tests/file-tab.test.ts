// A file's tab (PRD-37 C6): what it shows while loading, for an empty file, one that cannot be
// shown or read, one gone and back, a machine offline or too old; the version its viewer gets
// when the file changes; what it keeps while another tab is shown, and forgets on locking.
import { afterEach, beforeEach, describe, expect, it, onTestFinished } from 'vitest'
import { defineComponent, h } from 'vue'
import { downloadUrl } from '../src/files/api'
import { editOf } from '../src/files/edit/edits'
import { fileTabEntry, isKept, resetFileTabs } from '../src/files/fileTabs'
import { resetTextPrefs } from '../src/files/textPrefs'
import { registerViewer, viewersSnapshotForTest, type ViewerProps } from '../src/files/viewers'
import { lockNow } from '../src/lock'
import { machinesState } from '../src/machines'
import { closeTab, openFile, tabKey, tabs } from '../src/workspace/tabs'
import { fakeFile } from './edit-helpers'
import { viewOf } from './edit-view-helpers'
import {
  box,
  contentCalls,
  contentKey,
  filesChanged,
  flush,
  mountTab,
  numbered,
  openEvents,
  piece,
  serve,
  serveEdit,
  statOf,
  unmountTabsAfterEach,
  watched,
} from './file-tab-helpers'
import {
  answer,
  calls,
  error,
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
unmountTabsAfterEach()

/** What the editor of a tab holds. */
const textIn = (w: Parameters<typeof viewOf>[0]) => viewOf(w).state.doc.toString()

beforeEach(() => {
  resetFileTabs()
  resetTextPrefs()
})

describe('a file tab', () => {
  it('shows Loading… then the editor, the first piece read once (V3)', async () => {
    const reply = later()
    answer(contentKey('/w/a.txt'), reply.reply)
    watched('/w/a.txt', 'local', statOf('/w/a.txt', 12, 1))
    serveEdit('/w/a.txt', 'first line\nx')
    const w = mountTab()
    await flush()
    expect(w.get('[data-test=file-loading]').text()).toBe('Loading…')
    expect(w.find('[data-test=edit-frame]').exists()).toBe(false)
    reply.give(piece('first line\nx'))
    await flush()
    expect(w.find('[data-test=file-loading]').exists()).toBe(false)
    expect(w.find('[data-test=edit-frame]').exists()).toBe(true)
    expect(textIn(w)).toBe('first line\nx')
    expect(contentCalls('/w/a.txt')).toHaveLength(1)
  })

  it('an empty text file can be typed into; an empty picture only says so (V4)', async () => {
    fakeFile('/w/a.txt', '')
    fakeFile('/w/a.png', '')
    const w = mountTab()
    const png = mountTab('/w/a.png')
    await flush()
    expect(w.find('[data-test=file-empty]').exists()).toBe(false)
    viewOf(w).dispatch({ changes: { from: 0, insert: 'x' }, userEvent: 'input.type' })
    expect(editOf('local', '/w/a.txt')!.text()).toBe('x')
    expect(png.get('[data-test=file-empty]').text()).toBe('This file is empty.')
    expect(png.find('[data-test=edit-frame]').exists()).toBe(false)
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
    for (const [i, [reply, text]] of cases.entries()) {
      const path = `/w/${i}.txt`
      answer(contentKey(path), reply)
      watched(path, 'local', statOf(path, 0, 0, 'missing'))
      const w = mountTab(path)
      await flush()
      expect(w.get('[data-test=file-error]').text()).toBe(text)
      expect(w.find('[data-test=file-retry]').exists()).toBe(false)
      expect(w.find('[data-test=file-loading]').exists()).toBe(false)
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
    serveEdit('/w/a.txt', 'hello')
    const w = mountTab()
    await flush()
    expect(w.get('[data-test=file-error]').text()).toBe('Cannot read this file.')
    await w.get('[data-test=file-retry]').trigger('click')
    await flush()
    expect(contentCalls('/w/a.txt')).toHaveLength(2)
    expect(w.get('[data-test=file-error]').text()).toBe('Cannot read this file.')
    await w.get('[data-test=file-retry]').trigger('click')
    await flush()
    expect(textIn(w)).toBe('hello')
    expect(document.body.textContent).not.toContain("Can't reach")
  })

  it("a forward that timed out is not offline and is not tried again by itself (V28)", async () => {
    machinesState.list = [box()]
    answer(contentKey('/w/a.txt', 0, 'm1'), { status: 502 }, piece('hello'))
    serveEdit('/w/a.txt', 'hello', 'm1')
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
    expect(textIn(w)).toBe('hello')
  })

  it('a forward timing out keeps the content shown, with no offline notice (V28)', async () => {
    openEvents()
    const file = fakeFile('/w/a.txt', 'hello')
    const w = mountTab()
    await flush()
    file.failReads('MACHINE_UNREACHABLE', 502)
    file.set('other')
    filesChanged('/w/a.txt')
    await flush()
    expect(file.reads.length).toBeGreaterThan(1)
    expect(textIn(w)).toBe('hello')
    expect(w.find('[data-test=file-offline]').exists()).toBe(false)
    expect(w.find('[data-test=file-error]').exists()).toBe(false)
  })

  it('says a file is gone, keeping what it showed, and comes back with it (V6)', async () => {
    openEvents()
    const file = fakeFile('/w/a.txt', 'hello')
    const w = mountTab()
    await flush()
    file.remove()
    filesChanged('/w/a.txt')
    await flush()
    const notice = w.get('[data-test=file-gone]')
    expect(notice.text()).toBe('This file is no longer here.')
    expect(notice.attributes('role')).toBe('status')
    expect(textIn(w)).toBe('hello')
    expect(w.find('[data-gone]').exists()).toBe(true)

    const before = file.reads.length
    file.set('again')
    filesChanged('/w/a.txt')
    await flush()
    expect(w.find('[data-test=file-gone]').exists()).toBe(false)
    expect(w.find('[data-gone]').exists()).toBe(false)
    expect(file.reads.length).toBeGreaterThan(before)
    expect(contentCalls('/w/a.txt')).toHaveLength(1)
    expect(textIn(w)).toBe('again')
  })

  it('a file not there at first loads once it is (V6)', async () => {
    openEvents()
    answer(contentKey('/w/a.txt'), error(404, 'FILE_NOT_FOUND', 'That file does not exist.'))
    watched('/w/a.txt', 'local', statOf('/w/a.txt', 0, 0, 'missing'))
    const w = mountTab()
    await flush()
    expect(w.get('[data-test=file-error]').text()).toBe('That file does not exist.')
    answer(contentKey('/w/a.txt'), piece('here'))
    serveEdit('/w/a.txt', 'here')
    answer('POST /api/files/stat', statOf('/w/a.txt', 4, 1))
    filesChanged('/w/a.txt')
    await flush()
    expect(textIn(w)).toBe('here')
  })

  describe('a change (V7)', () => {
    let restore: () => void
    const VersionOnly = defineComponent({
      props: ['machine', 'path', 'line', 'version'],
      setup: (p: ViewerProps) => () => h('div', { 'data-test': 'version' }, String(p.version)),
    })

    beforeEach(() => {
      restore = viewersSnapshotForTest()
      registerViewer('image', VersionOnly)
    })
    afterEach(() => restore())

    it("gives the viewer a new version when the file's time or size changed", async () => {
      openEvents()
      serve('/w/a.png', 'hello', { mtime: 1 })
      const w = mountTab('/w/a.png')
      await flush()
      const version = () => w.get('[data-test=version]').text()
      // The watch's first stat is the same as the piece read.
      expect(version()).toBe('0')
      answer('POST /api/files/stat', statOf('/w/a.png', 5, 2))
      filesChanged('/w/a.png')
      await flush()
      expect(version()).toBe('1')
      answer('POST /api/files/stat', statOf('/w/a.png', 7, 2))
      filesChanged('/w/a.png')
      await flush()
      expect(version()).toBe('2')
      // The same again: nothing.
      filesChanged('/w/a.png')
      await flush()
      expect(version()).toBe('2')
      expect(contentCalls('/w/a.png')).toHaveLength(1)
    })

    it('an empty file that gets content is read again and shown by its viewer', async () => {
      openEvents()
      serve('/w/a.png', '')
      const w = mountTab('/w/a.png')
      await flush()
      expect(w.find('[data-test=file-empty]').exists()).toBe(true)
      answer(contentKey('/w/a.png'), piece('now'))
      answer('POST /api/files/stat', statOf('/w/a.png', 3, 2))
      filesChanged('/w/a.png')
      await flush()
      expect(contentCalls('/w/a.png')).toHaveLength(2)
      expect(w.find('[data-test=file-empty]').exists()).toBe(false)
      expect(w.get('[data-test=version]').text()).toBe('0')
    })
  })

  describe('another machine', () => {
    it('offline: keeps what it showed, greyed, with a notice; back: up to date (V8)', async () => {
      machinesState.list = [box()]
      const file = fakeFile('/w/a.txt', 'hello', {}, 'm1')
      const w = mountTab('/w/a.txt', 'm1')
      await flush()
      expect(textIn(w)).toBe('hello')

      machinesState.list[0]!.state = 'offline'
      await flush()
      const notice = w.get('[data-test=file-offline]')
      expect(notice.text()).toBe('box is offline. This may be out of date.')
      expect(notice.attributes('role')).toBe('status')
      expect(textIn(w)).toBe('hello')
      expect(w.find('[data-stale]').exists()).toBe(true)

      // Changed while offline: the stat once back says so.
      file.set('changed')
      machinesState.list[0]!.state = 'connected'
      await flush()
      expect(w.find('[data-test=file-offline]').exists()).toBe(false)
      expect(w.find('[data-stale]').exists()).toBe(false)
      expect(textIn(w)).toBe('changed')
    })

    it('back online while another tab was shown: no offline notice on coming back', async () => {
      machinesState.list = [box()]
      fakeFile('/w/a.txt', 'hello', {}, 'm1')
      const w = mountTab('/w/a.txt', 'm1')
      await flush()
      machinesState.list[0]!.state = 'offline'
      await flush()
      expect(w.find('[data-test=file-offline]').exists()).toBe(true)
      w.unmount()
      machinesState.list[0]!.state = 'connected'
      await flush()
      const again = mountTab('/w/a.txt', 'm1')
      await flush()
      expect(textIn(again)).toBe('hello')
      expect(again.find('[data-test=file-offline]').exists()).toBe(false)
      expect(again.find('[data-stale]').exists()).toBe(false)
    })

    it('offline from the start: only says so, and reads once connected (V8)', async () => {
      machinesState.list = [box({ state: 'offline' })]
      fakeFile('/w/a.txt', 'hello', {}, 'm1')
      const w = mountTab('/w/a.txt', 'm1')
      await flush()
      expect(w.get('[data-test=file-offline]').text()).toBe('box is offline.')
      expect(w.find('[data-test=edit-frame]').exists()).toBe(false)
      expect(contentCalls('/w/a.txt', 0, 'm1')).toHaveLength(0)
      machinesState.list[0]!.state = 'connected'
      await flush()
      expect(textIn(w)).toBe('hello')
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

    it('a Hub updated while its tab is open: the file is read and watched', async () => {
      machinesState.list = [box({ features: undefined, remoteVersion: '0.7.0' })]
      fakeFile('/w/a.txt', 'hello', {}, 'm1')
      const w = mountTab('/w/a.txt', 'm1')
      await flush()
      expect(w.find('[data-test=file-outdated]').exists()).toBe(true)
      machinesState.list = [box()]
      await flush()
      expect(textIn(w)).toBe('hello')
      expect(calls.some((c) => c.path === '/api/machines/m1/api/files/watch')).toBe(true)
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

  it('the notices sit outside what scrolls, and leave where it is scrolled to (V24)', async () => {
    openEvents()
    machinesState.list = [box()]
    fakeFile('/w/a.txt', numbered(300), {}, 'm1')
    const w = mountTab('/w/a.txt', 'm1')
    await flush()
    const scroll = viewOf(w).scrollDOM
    scroll.scrollTop = 1980
    machinesState.list[0]!.state = 'offline'
    await flush()
    expect(w.find('[data-test=file-offline]').exists()).toBe(true)
    expect(w.get('[data-test=text-editor]').find('[data-test=file-offline]').exists()).toBe(false)
    expect(viewOf(w).scrollDOM).toBe(scroll)
    expect(scroll.scrollTop).toBe(1980)
    machinesState.list[0]!.state = 'connected'
    await flush()
    expect(w.find('[data-test=file-offline]').exists()).toBe(false)
    expect(viewOf(w).scrollDOM).toBe(scroll)
    expect(scroll.scrollTop).toBe(1980)

    const file = fakeFile('/w/b.txt', numbered(300))
    const local = mountTab('/w/b.txt')
    await flush()
    const localScroll = viewOf(local).scrollDOM
    localScroll.scrollTop = 400
    file.remove()
    filesChanged('/w/b.txt')
    await flush()
    expect(local.get('[data-test=text-editor]').find('[data-test=file-gone]').exists()).toBe(false)
    expect(local.find('[data-test=file-gone]').exists()).toBe(true)
    expect(viewOf(local).scrollDOM).toBe(localScroll)
    expect(localScroll.scrollTop).toBe(400)
  })
})

describe("a Windows machine's OS known after its tab opened", () => {
  it('keeps the same state for the tab', async () => {
    machinesState.localOs = null
    serve('/W/A.txt', 'hello')
    mountTab('/W/A.txt')
    await flush()
    const entry = fileTabEntry('local', '/W/A.txt')
    machinesState.localOs = 'windows'
    expect(isKept(entry)).toBe(true)
    expect(fileTabEntry('local', '/w/a.txt')).toBe(entry)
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
    serveEdit('/w/a.txt', 'hello')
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
    expect(textIn(wrapper)).toBe('hello')
    expect(contentCalls('/w/a.txt')).toHaveLength(2)

    await router.push('/sessions/S1')
    await settle()
    await router.push('/files/c1')
    await settle()
    expect(textIn(wrapper)).toBe('hello')
    expect(contentCalls('/w/a.txt')).toHaveLength(2)

    const entry = fileTabEntry('local', '/w/a.txt')
    closeTab(tabKey(tab))
    await settle()
    expect(tabs.value.some((t) => t.kind === 'file')).toBe(false)
    expect(isKept(entry)).toBe(false)
    expect(editOf('local', '/w/a.txt')).toBeNull()
  })

  it('locking shows nothing of it; unlocked, a text goes on, anything else is read again (V11)', async () => {
    fakeFile('/w/a.txt', 'hello')
    serve('/w/a.bin', [0, 1], { kind: 'binary' })
    await signedInOnFile()
    expect(textIn(wrapper)).toBe('hello')
    const unlock = async () => {
      await settle()
      expect(wrapper.find('[data-test=lock-screen]').exists()).toBe(true)
      expect(wrapper.find('[data-test=file-tab]').exists()).toBe(false)
      answer('POST /api/unlock', { status: 204 })
      await wrapper.get('[data-test=lock-password]').setValue('pw')
      await wrapper.get('[data-test=lock-screen] form').trigger('submit')
      await settle()
    }
    lockNow()
    await unlock()
    expect(path()).toBe('/files/c1')
    expect(textIn(wrapper)).toBe('hello')
    expect(contentCalls('/w/a.txt')).toHaveLength(1)

    answer('POST /api/files/link', { status: 200, body: { code: 'c2' } })
    openFile('local', '/w/a.bin')
    await settle()
    expect(wrapper.find('[data-test=other-viewer]').exists()).toBe(true)
    expect(contentCalls('/w/a.bin')).toHaveLength(1)
    answer('POST /api/files/link/resolve', { status: 200, body: { machine: 'local', path: '/w/a.bin' } })
    lockNow()
    await unlock()
    expect(wrapper.find('[data-test=other-viewer]').exists()).toBe(true)
    expect(contentCalls('/w/a.bin')).toHaveLength(2)
  })

  it('coming back to the tab, where it was scrolled to is still known (V10)', async () => {
    fakeFile('/w/a.txt', numbered(300))
    await signedInOnFile()
    const entry = fileTabEntry('local', '/w/a.txt')
    expect(entry.scroll).toBeNull()
    await router.push('/sessions/S1')
    await settle()
    const { scroll } = entry
    expect(scroll).not.toBeNull()
    await router.push('/files/c1')
    await settle()
    expect(fileTabEntry('local', '/w/a.txt').scroll).toEqual(scroll)
    expect(contentCalls('/w/a.txt')).toHaveLength(1)
  })

  it('a change read while another tab is shown is there on coming back', async () => {
    openEvents()
    const file = fakeFile('/w/a.txt', 'one\n')
    await signedInOnFile()
    expect(textIn(wrapper)).toBe('one\n')
    await router.push('/sessions/S1')
    await settle()
    file.set('two\n')
    filesChanged('/w/a.txt')
    await settle()
    await router.push('/files/c1')
    await settle()
    expect(textIn(wrapper)).toBe('two\n')
  })
})

describe('a file being edited in its tab (PRD-40)', () => {
  const has = (w: ReturnType<typeof mountTab>, name: string) =>
    w.find(`[data-test=${name}]`).exists()
  const BIG = 'x'.repeat(10 * 1024 * 1024 + 1)

  it('is the editor at once, on this machine and another (V13)', async () => {
    machinesState.list = [box()]
    const files: [string, string, string][] = [
      ['/w/config.json', '{}', 'local'],
      ['/w/Makefile', 'all:', 'local'],
      ['/w/.env', 'A=1', 'local'],
      ['/w/a.txt', '', 'local'],
      ['/w/config.json', '{}', 'm1'],
      ['/w/a.txt', '', 'm1'],
    ]
    for (const [path, text, m] of files) {
      fakeFile(path, text, {}, m)
      const w = mountTab(path, m)
      await flush()
      expect(has(w, 'edit-frame')).toBe(true)
      viewOf(w).dispatch({ changes: { from: 0, insert: '#' }, userEvent: 'input.type' })
      expect(editOf(m, path)!.text()).toBe(`#${text}`)
      expect(has(w, 'mode-view')).toBe(false)
      w.unmount()
    }
  })

  it('too big: only shown, saying so, until it is smaller (V15)', async () => {
    openEvents()
    const file = fakeFile('/w/a.txt', BIG)
    const w = mountTab()
    await flush()
    expect(has(w, 'text-viewer')).toBe(true)
    expect(has(w, 'text-editor')).toBe(false)
    expect(has(w, 'edit-toolbar')).toBe(false)
    expect(w.get('[data-test=edit-note]').text()).toBe('This file is too big to edit here.')
    file.set('small')
    filesChanged('/w/a.txt')
    await flush()
    expect(textIn(w)).toBe('small')
    expect(has(w, 'edit-note')).toBe(false)

    fakeFile('/w/a.md', BIG)
    const md = mountTab('/w/a.md')
    await flush()
    expect(has(md, 'edit-toolbar')).toBe(true)
    expect(has(md, 'mode-edit')).toBe(true)
  })

  it('small when opened, too big since: the viewer shows what is there now', async () => {
    openEvents()
    const file = fakeFile('/w/a.txt', 'small')
    const w = mountTab()
    await flush()
    file.set(BIG)
    filesChanged('/w/a.txt')
    await flush()
    expect(has(w, 'edit-note')).toBe(true)
    expect(w.get('[data-test=text-code]').text()).toMatch(/^x+$/)
  })

  it('too big and grown: the viewer reads what is new, also after unlocking', async () => {
    openEvents()
    const file = fakeFile('/w/a.txt', BIG)
    const first = mountTab()
    await flush()
    const { version } = fileTabEntry('local', '/w/a.txt')
    expect(version).toBe(0)
    file.set(`${BIG}y`)
    filesChanged('/w/a.txt')
    await flush()
    expect(fileTabEntry('local', '/w/a.txt').version).toBe(1)
    // As locking does. The first stat after it is where the tab starts from.
    first.unmount()
    resetFileTabs()
    mountTab()
    await flush()
    expect(fileTabEntry('local', '/w/a.txt').version).toBe(0)
    file.set(`${BIG}yz`)
    filesChanged('/w/a.txt')
    await flush()
    expect(fileTabEntry('local', '/w/a.txt').version).toBe(1)
  })

  it('pictures and other files are as they were (V16)', async () => {
    const restore = viewersSnapshotForTest()
    onTestFinished(restore)
    registerViewer('image', defineComponent({ setup: () => () => h('i', { 'data-test': 'image' }) }))
    serve('/w/a.svg', '<svg/>')
    serve('/w/a.bin', [0, 1], { kind: 'binary' })
    const svg = mountTab('/w/a.svg')
    const bin = mountTab('/w/a.bin')
    await flush()
    expect(has(svg, 'image')).toBe(true)
    expect(has(bin, 'other-viewer')).toBe(true)
    expect(editOf('local', '/w/a.svg')).toBeNull()
    expect(editOf('local', '/w/a.bin')).toBeNull()
  })

  it('no text any more: offered for download, also on coming back, until it is text (V17)', async () => {
    openEvents()
    const file = fakeFile('/w/a.txt', 'hello')
    const w = mountTab()
    await flush()
    file.set('\0\0')
    filesChanged('/w/a.txt')
    await flush()
    expect(editOf('local', '/w/a.txt')!.phase).toBe('not-text')
    expect(has(w, 'other-viewer')).toBe(true)
    expect(w.get('[data-test=file-size]').text()).toBe('2 B')
    expect(has(w, 'edit-frame')).toBe(false)
    w.unmount()
    const again = mountTab()
    await flush()
    expect(has(again, 'other-viewer')).toBe(true)
    expect(has(again, 'edit-frame')).toBe(false)

    const reads = contentCalls('/w/a.txt').length
    file.set('text again')
    filesChanged('/w/a.txt')
    await flush()
    expect(contentCalls('/w/a.txt').length).toBeGreaterThan(reads)
    expect(textIn(again)).toBe('text again')

    // While another tab is shown.
    again.unmount()
    file.set('\0')
    filesChanged('/w/a.txt')
    await flush()
    const back = mountTab()
    await flush()
    expect(has(back, 'other-viewer')).toBe(true)
  })
})
