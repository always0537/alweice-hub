// A path renamed or moved in the Hub (PRD-38 I17): the file tabs and the panel's places follow it
// to the new path, in this window and in the other Hub windows of this browser.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Session } from '../src/api'
import { fileTabEntry } from '../src/files/fileTabs'
import { RETARGET_CHANNEL, retargetPath } from '../src/files/manage'
import { PANEL_KEY, PANEL_LAST_KEY, type PanelLocation } from '../src/files/panel'
import { panes, setRoot, toggleExpanded } from '../src/files/panes'
import { pathKey } from '../src/files/path'
import { resetTree, treeState } from '../src/files/tree'
import { session as appSession } from '../src/session'
import { closeRightPanel, openRightPanel, resetRightPanel } from '../src/workspace/layout'
import { activeTab, openFile, tabs, TABS_KEY } from '../src/workspace/tabs'
import {
  answer,
  calls,
  fakeFetch,
  FakeBroadcastChannel,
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

/**
 * Every folder is there and empty, every file is `x`, every stat says nothing changed; the rest
 * (the links among it) as the test answers.
 */
function anyPath(path: string, init: RequestInit = {}): Promise<Response> {
  const json = (body: unknown) =>
    Promise.resolve(new Response(JSON.stringify(body), { status: 200 }))
  const list = /^\/api\/files\/list\?path=([^&]*)&offset=0$/.exec(path)
  if (list) {
    const p = decodeURIComponent(list[1]!)
    return json({
      path: p === '~' ? '/home/u' : p,
      parent: null,
      roots: ['/'],
      total: 0,
      offset: 0,
      entries: [],
      mtime: 1,
    })
  }
  if (/^\/api\/files\/content\?/.test(path)) {
    return Promise.resolve(
      new Response('x', {
        status: 200,
        headers: { 'X-File-Size': '1', 'X-File-Mtime': '1', 'X-File-Kind': 'text' },
      }),
    )
  }
  if (/\/api\/files\/watch$/.test(path)) return json({ lease: 'L1', watching: [], fallback: [] })
  if (/\/api\/files\/stat$/.test(path)) {
    const { paths } = JSON.parse(String(init.body)) as { paths: string[] }
    return json({
      items: paths.map((p) =>
        /\.txt$/.test(p)
          ? { path: p, kind: 'file', size: 1, mtime: 1 }
          : { path: p, kind: 'dir', mtime: 1 },
      ),
    })
  }
  return fakeFetch(path, init)
}

beforeEach(() => {
  vi.stubGlobal('fetch', vi.fn(anyPath))
  resetRightPanel()
  resetTree()
})

afterEach(() => {
  closeRightPanel()
  vi.restoreAllMocks()
})

const S1 = sessionOf('S1', { cwd: '/w/a/sub' })
const S2 = sessionOf('S2', { cwd: '/w/a' })

function signedInWith(sessions: Session[]) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/sessions', { status: 200, body: { sessions, seq: 0, run: 'R' } })
  for (const s of sessions) answer(`GET /api/sessions/${s.id}/items`, 'pending')
}

const LINK = 'POST /api/files/link'
const links = () => calls.filter((c) => `${c.method} ${c.path}` === LINK)
const contentReads = () => calls.filter((c) => c.path.startsWith('/api/files/content?'))
const file = (path: string) => ({ kind: 'file', machine: 'local', path })
const code = (c: string) => ({ status: 200, body: { code: c } })

/** Signed in on S1, with x.txt and y.txt open as tabs (x.txt current). */
async function twoFiles() {
  answer(LINK, code('cy'), code('cx'))
  signedInWith([S1])
  await open('/sessions/S1')
  openFile('local', '/w/a/b/y.txt')
  await settle()
  openFile('local', '/w/a/x.txt')
  await settle()
  expect(router.currentRoute.value.fullPath).toBe('/files/cx')
  expect(activeTab.value).toEqual(file('/w/a/x.txt'))
}

describe('file tabs', () => {
  it('move to the new path with the same content, once both new codes are had', async () => {
    await twoFiles()
    const entry = fileTabEntry('local', '/w/a/x.txt')
    const text = entry.text
    expect(text).not.toBeNull()
    const scroller = () => wrapper.get('[data-test=text-scroll]').element as HTMLElement
    const before = scroller()
    before.scrollTop = 0
    const remembered = entry.scroll
    const reads = contentReads().length
    const linksBefore = links().length
    const first = later()
    const second = later()
    answer(LINK, first.reply, second.reply)
    const replace = vi.spyOn(router, 'replace')
    const push = vi.spyOn(router, 'push')

    const done = retargetPath('local', '/w/a', '/w/c')
    await settle()
    expect(
      links()
        .slice(linksBefore)
        .map((c) => JSON.parse(c.body!)),
    ).toEqual([
      { machine: 'local', path: '/w/c/b/y.txt' },
      { machine: 'local', path: '/w/c/x.txt' },
    ])
    first.give(code('ny'))
    await settle()
    expect(
      tabs.value.filter((t) => t.kind === 'file').map((t) => (t as { path: string }).path),
    ).toEqual(['/w/a/b/y.txt', '/w/a/x.txt'])
    second.give(code('nx'))
    await done
    await settle()

    expect(tabs.value.filter((t) => t.kind === 'file')).toEqual([
      file('/w/c/b/y.txt'),
      file('/w/c/x.txt'),
    ])
    expect(activeTab.value).toEqual(file('/w/c/x.txt'))
    expect(router.currentRoute.value.fullPath).toBe('/files/nx')
    expect(replace).toHaveBeenCalledTimes(1)
    expect(push).not.toHaveBeenCalled()
    const moved = fileTabEntry('local', '/w/c/x.txt')
    expect(moved).toBe(entry)
    expect(moved.path).toBe('/w/c/x.txt')
    expect(moved.scroll).toEqual(remembered ?? { line: 0, offset: 0 })
    // The view was made anew for the new path, from what the tab knew.
    expect(scroller()).not.toBe(before)
    expect(moved.text).toBe(text)
    expect(contentReads()).toHaveLength(reads)
    // What this window keeps for a page loaded again holds the new paths.
    expect(sessionStorage.getItem(TABS_KEY)).toContain('/w/c/x.txt')
    expect(sessionStorage.getItem(TABS_KEY)).not.toContain('/w/a/x.txt')
  })

  it('stay as they are when a new code cannot be had', async () => {
    await twoFiles()
    answer(LINK, code('ny'), 'network-error')
    await retargetPath('local', '/w/a', '/w/c')
    await settle()
    expect(tabs.value.filter((t) => t.kind === 'file')).toEqual([
      file('/w/a/b/y.txt'),
      file('/w/a/x.txt'),
    ])
    expect(router.currentRoute.value.fullPath).toBe('/files/cx')
    expect(fileTabEntry('local', '/w/a/x.txt').path).toBe('/w/a/x.txt')
    appSession.phase = 'ready'
  })
})

describe('panel places', () => {
  const loc = (root: string, expanded: string[] = [], machine = 'local'): PanelLocation => ({
    machine,
    root,
    expanded,
  })
  const kept = (storage: Storage, key: string) =>
    JSON.parse(storage.getItem(key) ?? 'null') as Record<string, PanelLocation>

  it('move to the new path, here and in what is kept, and nowhere else', async () => {
    sessionStorage.setItem(
      PANEL_KEY,
      JSON.stringify({
        'm1/S9': loc('/w/a', [], 'm1'),
        'local/S3': loc('/w/ab', ['/w/ab/k']),
      }),
    )
    signedInWith([S1, S2])
    await open('/sessions/S2')
    await router.push('/sessions/S1')
    await settle()
    openRightPanel()
    setRoot(panes.main, '/w/a/sub')
    toggleExpanded(panes.main, '/w/a/sub/k')
    await settle()
    expect(panes.main.location).toEqual(loc('/w/a/sub', ['/w/a/sub/k']))
    expect(treeState.folders.get(pathKey('local', '/w/a/sub'))?.status).toBe('ready')

    await retargetPath('local', '/w/a', '/w/c')
    await settle()
    expect(panes.main.location).toEqual(loc('/w/c/sub', ['/w/c/sub/k']))
    expect(treeState.folders.has(pathKey('local', '/w/a/sub'))).toBe(false)
    const read = treeState.folders.get(pathKey('local', '/w/c/sub'))
    expect(read?.status === 'ready' && read.path).toBe('/w/c/sub')
    for (const storage of [kept(sessionStorage, PANEL_KEY), kept(localStorage, PANEL_LAST_KEY)]) {
      expect(storage['local/S1']).toEqual(loc('/w/c/sub', ['/w/c/sub/k']))
      expect(storage['local/S2']).toEqual(loc('/w/c'))
      expect(storage['m1/S9']).toEqual(loc('/w/a', [], 'm1'))
      expect(storage['local/S3']).toEqual(loc('/w/ab', ['/w/ab/k']))
    }
  })

  it('tell paths apart without case on a Windows machine', async () => {
    answer('GET /api/hub', {
      status: 200,
      body: { api: 1, version: '0.9.0', pid: 1, os: 'windows' },
    })
    sessionStorage.setItem(
      PANEL_KEY,
      JSON.stringify({ 'local/S3': loc('C:\\W\\A\\Sub', ['C:\\W\\A\\Sub\\K']) }),
    )
    signedInWith([S1])
    await open('/sessions/S1')
    await retargetPath('local', 'c:\\w\\a', 'C:\\w\\c')
    expect(kept(sessionStorage, PANEL_KEY)['local/S3']).toEqual(
      loc('C:\\w\\c\\Sub', ['C:\\w\\c\\Sub\\K']),
    )
  })
})

describe('other windows', () => {
  it('are told, and one told follows without telling again', async () => {
    await twoFiles()
    const other = new FakeBroadcastChannel(RETARGET_CHANNEL)
    const heard: unknown[] = []
    other.onmessage = (e) => heard.push(e.data)

    answer(LINK, code('ny'), code('nx'))
    await retargetPath('local', '/w/a', '/w/c')
    expect(heard).toEqual([{ machine: 'local', from: '/w/a', to: '/w/c' }])

    // Another window moved /w/c to /w/d: this one follows, by itself.
    const third = new FakeBroadcastChannel(RETARGET_CHANNEL)
    const thirdHeard: unknown[] = []
    third.onmessage = (e) => thirdHeard.push(e.data)
    answer(LINK, code('my'), code('mx'))
    other.postMessage({ machine: 'local', from: '/w/c', to: '/w/d' })
    await settle()
    expect(tabs.value.filter((t) => t.kind === 'file')).toEqual([
      file('/w/d/b/y.txt'),
      file('/w/d/x.txt'),
    ])
    expect(router.currentRoute.value.fullPath).toBe('/files/mx')
    expect(heard).toHaveLength(1)
    expect(thirdHeard).toEqual([{ machine: 'local', from: '/w/c', to: '/w/d' }])
    other.close()
    third.close()
  })
})
