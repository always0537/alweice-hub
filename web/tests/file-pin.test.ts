// The main file list pinned (PRD-43 I6): it stays while the user goes between conversations, what
// it does is kept for none of them, and unpinned it goes where the current conversation has it.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { MachineView, Session } from '../src/api'
import { PANEL_KEY, PANEL_LAST_KEY, type PanelLocation } from '../src/files/panel'
import {
  goUp,
  panelState,
  panes,
  retargetRoots,
  setMachine,
  setRoot,
  toggleExpanded,
} from '../src/files/panes'
import { pinMain, pinned, unpinMain } from '../src/files/pin'
import { PANES_KEY, PANES_LAST_KEY } from '../src/files/savedPanes'
import { folderOf, resetTree } from '../src/files/tree'
import { lockNow, lockState } from '../src/lock'
import { resetSession } from '../src/session'
import { resetSessions, sessionsOf } from '../src/sessions'
import { closeRightPanel, openRightPanel, resetRightPanel } from '../src/workspace/layout'
import { activeTab, closeTab, moveTab, openFile, tabKey, tabs, type Tab } from '../src/workspace/tabs'
import {
  answer,
  calls,
  error,
  fakeFetch,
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
import { byTest, dir, file, hello, LIST, listed, m1, names, page } from './tree-helpers'

useFakeCore()

/**
 * What a test does not answer itself: any folder is there and empty, any file a tab shows is `x`,
 * a file's code is its path, and every stat says a path is unchanged (`kinds` for others).
 */
let kinds: Record<string, string> = {}
let set = new Set<string>()
const give = (key: string, ...r: Parameters<typeof answer> extends [string, ...infer R] ? R : never) => {
  set.add(key)
  answer(key, ...r)
}

function anyCore(path: string, init: RequestInit = {}): Promise<Response> {
  const method = init.method ?? 'GET'
  if (set.has(`${method} ${path}`)) return fakeFetch(path, init)
  const json = (body: unknown) => {
    calls.push({ method, path, headers: {}, body: init.body as string | undefined })
    return Promise.resolve(new Response(JSON.stringify(body), { status: 200 }))
  }
  const home = (p: string) => (p === '~' ? '/home/u' : p)
  const list = /\/api\/files\/list\?path=([^&]*)&offset=0$/.exec(path)
  if (list) return json(page(home(decodeURIComponent(list[1]!)), []).body)
  if (/\/api\/files\/content\?/.test(path)) {
    return Promise.resolve(
      new Response('x', {
        status: 200,
        headers: { 'X-File-Size': '1', 'X-File-Mtime': '1', 'X-File-Kind': 'text' },
      }),
    )
  }
  if (path === '/api/files/link') {
    const { machine, path: p } = JSON.parse(String(init.body)) as { machine: string; path: string }
    return json({ code: encodeURIComponent(`${machine}:${p}`).replace(/%/g, '_') })
  }
  if (path === '/api/files/link/resolve') {
    const { code } = JSON.parse(String(init.body)) as { code: string }
    const [machine, p] = decodeURIComponent(code.replace(/_/g, '%')).split(':')
    return json({ machine, path: p })
  }
  if (/\/api\/files\/watch$/.test(path)) return json({ lease: 'L1', watching: [], fallback: [] })
  if (/\/api\/files\/stat$/.test(path)) {
    const { paths } = JSON.parse(String(init.body)) as { paths: string[] }
    return json({
      items: paths.map((p) => ({ path: home(p), kind: kinds[p] ?? 'dir', size: 1, mtime: 1 })),
    })
  }
  return fakeFetch(path, init)
}

beforeEach(() => {
  kinds = {}
  set = new Set()
  vi.stubGlobal('fetch', vi.fn(anyCore))
  resetRightPanel()
  resetTree()
})
afterEach(() => {
  closeRightPanel()
})

const S1 = sessionOf('S1', { cwd: '/w/p' })
const S2 = sessionOf('S2', { cwd: '/w/q' })
const S3 = sessionOf('S3', { cwd: '/w/r' })
const S9 = sessionOf('S9', { cwd: '/r/x' })
const LOCAL = [S1, S2, S3]

function signedInWith(sessions: Session[] = LOCAL, machines: MachineView[] = [m1]) {
  answer('GET /api/auth/state', state(true, true))
  answer('GET /api/sessions', { status: 200, body: { sessions, seq: 0, run: 'R' } })
  answer('GET /api/machines', { status: 200, body: { machines, configHosts: [] } })
  for (const s of sessions) answer(`GET /api/sessions/${s.id}/items`, 'pending')
  answer('GET /api/machines/m1/api/sessions', {
    status: 200,
    body: { sessions: [S9], seq: 0, run: 'Ra' },
  })
  answer('GET /api/machines/m1/api/agents', { status: 200, body: { agents: [] } })
  answer('GET /api/machines/m1/api/sessions/S9/items', 'pending')
}

/** The page loaded at `path` with the panel open. */
async function start(path = '/sessions/S1') {
  signedInWith()
  await open(path)
  openRightPanel()
  await settle()
  await hello()
}

const loc = (root: string, expanded: string[] = [], machine = 'local'): PanelLocation => ({
  machine,
  root,
  expanded,
})
const where = () => panes.main.location
const go = async (path: string) => {
  await router.push(path)
  await settle()
}
async function openTab(path: string, m = 'local') {
  openFile(m, path)
  await settle()
}
const keyOf = (kind: 'session' | 'file', idOrPath: string) =>
  tabKey(tabs.value.find((t) => t.kind === kind && (t.kind === 'session' ? t.id : t.path) === idOrPath)!)
async function close(kind: 'session' | 'file', idOrPath: string) {
  closeTab(keyOf(kind, idOrPath))
  await settle()
}
const kept = () => [sessionStorage.getItem(PANEL_KEY), localStorage.getItem(PANEL_LAST_KEY)]
const keptOf = (owner: string) =>
  (JSON.parse(kept()[0] ?? '{}') as Record<string, PanelLocation>)[owner]
const tree = () => wrapper.get('[data-test=tree]').element as HTMLElement
async function scrollTree(top: number) {
  tree().scrollTop = top
  tree().dispatchEvent(new Event('scroll'))
  await settle()
}
let seq = 0
async function machineEvent(type: string, data: unknown) {
  lastSocket().serverSend({ machine: 'local', seq: ++seq, type, session: null, data })
  await settle()
}
const removeM1 = () => machineEvent('machine.removed', { id: 'm1', name: 'B' })

describe('pinned, going between conversations (V1)', () => {
  it('leaves the machine, the root, the folders open and the scroll', async () => {
    give(LIST('/w/x'), page('/w/x', [dir('a'), ...Array.from({ length: 200 }, (_, i) => file(`f${i}`))]))
    await start()
    setRoot(panes.main, '/w/x')
    toggleExpanded(panes.main, '/w/x/a')
    await settle()
    await scrollTree(840)
    pinMain()
    // Another conversation, one opened for the first time, one of another machine.
    for (const path of ['/sessions/S2', '/sessions/S1', '/sessions/S3', '/m/m1/sessions/S9']) {
      await go(path)
      expect(where()).toEqual(loc('/w/x', ['/w/x/a']))
      expect(tree().scrollTop).toBe(840)
      expect(pinned.value).toBe(true)
    }
    expect(panelState.owner).toBe('m1/S9')
  })

  it("a first place still waited for no longer moves it, nor does an offline machine's", async () => {
    signedInWith()
    answer('GET /api/machines', {
      status: 200,
      body: { machines: [{ ...m1, state: 'offline' }], configHosts: [] },
    })
    answer(
      'GET /api/machines/m1/api/sessions',
      error(502, 'MACHINE_OFFLINE', 'B is offline.'),
      { status: 200, body: { sessions: [S9], seq: 0, run: 'Ra' } },
    )
    await open('/m/m1/sessions/S9')
    openRightPanel()
    await settle()
    expect(where()).toEqual(loc('~', [], 'm1'))
    pinMain()
    await hello()
    await machineEvent('machine.state', { id: 'm1', state: 'connected' })
    await machineEvent('machine.resync', { id: 'm1' })
    expect(sessionsOf('m1').sessions?.map((s) => s.id)).toEqual(['S9'])
    expect(pinned.value).toBe(true)
    expect(where()).toEqual(loc('/home/u', [], 'm1'))
    expect(kept()).toEqual([null, null])
  })
})

describe('pinned, moved by the user (V2, V3)', () => {
  it('goes there, stays pinned, and is kept for no conversation', async () => {
    give(LIST('/w/p'), page('/w/p', [dir('docs')], { parent: '/w' }))
    const drives = page('/w/typed', [], { parent: '/w' })
    give(LIST('/w/typed'), { ...drives, body: { ...drives.body, roots: ['/', '/mnt'] } })
    answer('GET /api/agents', { status: 200, body: { agents: [] } })
    await start()
    await go('/sessions/S2')
    await go('/sessions/S1')
    const before = kept()
    expect(before[0]).toContain('/w/q')
    await wrapper.get('[data-test=panel-pin]').trigger('click')
    const at = async (expected: PanelLocation) => {
      await settle()
      expect(where()).toEqual(expected)
      expect(pinned.value).toBe(true)
      expect(kept()).toEqual(before)
    }

    toggleExpanded(panes.main, '/w/p/docs')
    await at(loc('/w/p', ['/w/p/docs']))

    await wrapper.get('[data-path="/w/p/docs"] [data-test=tree-menu]').trigger('click')
    await settle()
    await wrapper.get('[data-test=row-menu] [data-action=set-root]').trigger('click')
    await at(loc('/w/p/docs'))

    await wrapper.get('[data-test=panel-path]').setValue('/w/typed')
    await wrapper.get('[data-test=panel-path]').trigger('keydown', { key: 'Enter' })
    await at(loc('/w/typed'))

    await wrapper.findAll('[data-test=panel-drive]')[1]!.trigger('click')
    await at(loc('/mnt'))

    goUp(panes.main, '/')
    await at(loc('/', ['/mnt']))

    await wrapper.get('[data-test=panel-places]').trigger('click')
    await settle()
    await wrapper.get('[data-test=place-home]').trigger('click')
    // `~` read as the machine spells it.
    await at(loc('/home/u'))

    setMachine(panes.main, 'm1')
    await at(loc('/home/u', [], 'm1'))

    // The other conversations too, on the way to them.
    await go('/sessions/S2')
    await at(loc('/home/u', [], 'm1'))
  })
})

describe('unpinned (V4, V5, V6)', () => {
  it("goes at once where the current conversation has it, a new one to its folder", async () => {
    await start()
    setRoot(panes.main, '/w/p/src')
    await go('/sessions/S2')
    pinMain()
    await go('/sessions/S1')
    unpinMain()
    expect(where()).toEqual(loc('/w/p/src'))
    pinMain()
    await go('/sessions/S3')
    unpinMain()
    expect(where()).toEqual(loc('/w/r'))
    expect(keptOf('local/S3')).toEqual(loc('/w/r'))
    // Following again.
    await go('/sessions/S2')
    expect(where()).toEqual(loc('/w/q'))
  })

  it("on a file's tab, where the last conversation's is", async () => {
    await start()
    pinMain()
    await go('/sessions/S2')
    await openTab('/w/a.md')
    expect(activeTab.value?.kind).toBe('file')
    unpinMain()
    expect(where()).toEqual(loc('/w/q'))
  })

  it('with no tab of a conversation, at home, kept for none', async () => {
    await start()
    pinMain()
    setRoot(panes.main, '/w/x')
    await close('session', 'S1')
    const before = kept()
    unpinMain()
    expect(where()).toEqual(loc('~'))
    await settle()
    toggleExpanded(panes.main, '/home/u/a')
    expect(where()).toEqual(loc('/home/u', ['/home/u/a']))
    expect(kept()).toEqual(before)
    expect(panelState.owner).toBe(null)
  })

  it("the last conversation's tab closed, at home, not where it had the list (V5)", async () => {
    await start()
    setRoot(panes.main, '/w/p/src')
    pinMain()
    await openTab('/w/a.md')
    await close('session', 'S1')
    expect(activeTab.value?.kind).toBe('file')
    const before = kept()
    unpinMain()
    await settle()
    expect(where()).toEqual(loc('/home/u'))
    expect(kept()).toEqual(before)
  })

  it('the conversation closed, others open: the tab nearest, the left one of two as near (V6)', async () => {
    await start()
    await go('/sessions/S2')
    await go('/sessions/S3')
    pinMain()
    await openTab('/w/a.md')
    await close('session', 'S3')
    // S1, the file, S2.
    moveTab(keyOf('file', '/w/a.md'), 1)
    await settle()
    expect(tabs.value.map((t: Tab) => t.kind)).toEqual(['session', 'file', 'session'])
    unpinMain()
    expect(where()).toEqual(loc('/w/p'))
    expect(panelState.owner).toBe('local/S1')

    pinMain()
    await openTab('/w/b.md')
    await close('session', 'S1')
    unpinMain()
    expect(where()).toEqual(loc('/w/q'))
  })
})

describe('its machine removed (V7)', () => {
  it('a conversation here is current: unpinned, where that one has it', async () => {
    await start()
    setRoot(panes.main, '/w/p/src')
    pinMain()
    setMachine(panes.main, 'm1')
    await settle()
    await removeM1()
    expect(pinned.value).toBe(false)
    expect(where()).toEqual(loc('/w/p/src'))
    expect(keptOf('local/S1')).toEqual(loc('/w/p/src'))
  })

  it("the current conversation is that machine's: where the one gone to has it", async () => {
    await start()
    setRoot(panes.main, '/w/p/src')
    await go('/m/m1/sessions/S9')
    pinMain()
    const before = keptOf('m1/S9')
    await removeM1()
    expect(activeTab.value).toMatchObject({ kind: 'session', id: 'S1' })
    expect(pinned.value).toBe(false)
    expect(where()).toEqual(loc('/w/p/src'))
    // The home folder shown on the way is not kept for it.
    expect(keptOf('m1/S9')).toEqual(before)
  })

  it("gone to a file's tab instead: the conversation nearest it", async () => {
    await start()
    await openTab('/w/a.md')
    await go('/m/m1/sessions/S9')
    pinMain()
    await removeM1()
    expect(activeTab.value).toMatchObject({ kind: 'file', path: '/w/a.md' })
    expect(where()).toEqual(loc('/w/p'))
    expect(panelState.owner).toBe('local/S1')
  })

  it('no other conversation: at home, kept for none', async () => {
    await start('/m/m1/sessions/S9')
    pinMain()
    const before = kept()
    await removeM1()
    expect(tabs.value).toEqual([])
    expect(pinned.value).toBe(false)
    expect(where()).toEqual(loc('/home/u'))
    expect(kept()).toEqual(before)
  })

  it('not pinned, at home for the same conversation, as before', async () => {
    await start()
    setMachine(panes.main, 'm1')
    await settle()
    await removeM1()
    expect(where()).toEqual(loc('/home/u'))
    expect(keptOf('local/S1')).toEqual(loc('/home/u'))
  })
})

describe('what does not unpin it (V8)', () => {
  it('its machine offline: greyed, still pinned', async () => {
    give(LIST('/r/x', 0, 'm1'), page('/r/x', [file('r.txt')], { parent: '/r' }))
    await start('/m/m1/sessions/S9')
    pinMain()
    await machineEvent('machine.state', { id: 'm1', state: 'offline' })
    expect(names()).toEqual(['r.txt'])
    expect(tree().dataset.stale).toBe('true')
    expect(pinned.value).toBe(true)
    expect(where()).toEqual(loc('/r/x', [], 'm1'))
  })

  it('its root gone: says why, and shows it once it is there again', async () => {
    vi.useFakeTimers()
    try {
      give(LIST('/w/gone'), error(404, 'DIR_NOT_FOUND', 'No such folder.'))
      kinds['/w/gone'] = 'missing'
      await start()
      pinMain()
      setRoot(panes.main, '/w/gone')
      await settle()
      expect(byTest('panel-error').text()).toContain('No such folder.')
      expect(pinned.value).toBe(true)

      give(LIST('/w/gone'), page('/w/gone', [file('back.txt')]))
      kinds['/w/gone'] = 'dir'
      await vi.advanceTimersByTimeAsync(31_000)
      await settle()
      expect(names()).toEqual(['back.txt'])
      expect(where()).toEqual(loc('/w/gone'))
      expect(pinned.value).toBe(true)
    } finally {
      vi.useRealTimers()
    }
  })

  it('its root renamed: at the new path', async () => {
    await start()
    pinMain()
    setRoot(panes.main, '/w/old/in')
    await settle()
    retargetRoots('local', '/w/old', '/w/new')
    await settle()
    expect(where()).toEqual(loc('/w/new/in'))
    expect(folderOf('local', '/w/new/in')?.status).toBe('ready')
    expect(pinned.value).toBe(true)
  })
})

describe('the button (V9)', () => {
  const pin = () => wrapper.get('[data-test=panel-pin]')

  it('says and shows what it does, and keeps the focus', async () => {
    await start()
    ;(pin().element as HTMLElement).focus()
    expect(pin().attributes('aria-label')).toBe('Pin this panel')
    expect(pin().attributes()).not.toHaveProperty('data-pinned')
    expect(pin().classes()).toContain('text-muted')
    await pin().trigger('click')
    expect(pin().attributes('aria-label')).toBe('Unpin and follow the chat')
    expect(pin().attributes('data-tip')).toBe('Unpin and follow the chat')
    expect(pin().attributes()).toHaveProperty('data-pinned')
    expect(pin().classes()).toEqual(expect.arrayContaining(['bg-accent', 'text-accent-ink']))
    expect(document.activeElement).toBe(pin().element)
    await pin().trigger('click')
    expect(pin().attributes('aria-label')).toBe('Pin this panel')
    expect(document.activeElement).toBe(pin().element)
  })

  it('cannot be pressed while the place is not known', async () => {
    const list = later()
    signedInWith()
    answer('GET /api/sessions', list.reply)
    await open('/sessions/S1')
    openRightPanel()
    await settle()
    expect(where()).toBe(null)
    expect(pin().attributes('aria-disabled')).toBe('true')
    await pin().trigger('click')
    expect(pinned.value).toBe(false)
    list.give({ status: 200, body: { sessions: LOCAL, seq: 0, run: 'R' } })
    await settle()
    expect(where()).toEqual(loc('/w/p'))
    expect(pin().attributes()).not.toHaveProperty('aria-disabled')
  })
})

/** The page loaded again: the storage stays, what the page knew goes. */
async function reload(path: string) {
  wrapper.unmount()
  resetSession()
  resetSessions()
  signedInWith()
  await open(path)
}

async function unlock() {
  answer('POST /api/unlock', { status: 204 })
  await wrapper.get('[data-test=lock-password]').setValue('pw')
  await wrapper.get('[data-test=lock-screen] form').trigger('submit')
  await settle()
  expect(lockState.locked).toBe(false)
}

const saved = (location: PanelLocation | null) =>
  JSON.stringify({ pinned: location, extra: [], active: 0 })

describe('loaded again (V10)', () => {
  it('pinned where it was, from the top; unpinned, where the conversation has it', async () => {
    give(LIST('/w/x'), page('/w/x', [dir('a'), ...Array.from({ length: 200 }, (_, i) => file(`f${i}`))]))
    await start()
    setRoot(panes.main, '/w/p/src')
    pinMain()
    setRoot(panes.main, '/w/x')
    toggleExpanded(panes.main, '/w/x/a')
    await settle()
    await scrollTree(840)
    expect(panes.main.scrollTop).toBe(840)

    await reload('/sessions/S1')
    expect(pinned.value).toBe(true)
    expect(where()).toEqual(loc('/w/x', ['/w/x/a']))
    expect(panes.main.scrollTop).toBe(0)
    expect(tree().scrollTop).toBe(0)
    unpinMain()
    expect(where()).toEqual(loc('/w/p/src'))
    await reload('/sessions/S1')
    expect(pinned.value).toBe(false)
  })

  it("on a file's tab, the current conversation is the nearest one's", async () => {
    await start()
    await openTab('/w/a.md')
    await go('/sessions/S2')
    pinMain()
    setRoot(panes.main, '/w/x')
    // S1, the file, S2: as near, the left one.
    expect(tabs.value.map((t) => t.kind)).toEqual(['session', 'file', 'session'])
    await openTab('/w/a.md')
    await reload(router.currentRoute.value.fullPath)
    expect(activeTab.value?.kind).toBe('file')
    expect(where()).toEqual(loc('/w/x'))
    expect(panelState.owner).toBe('local/S1')
    unpinMain()
    expect(where()).toEqual(loc('/w/p'))
  })

  it('pinned on a machine removed meanwhile: unpinned, where the conversation has it', async () => {
    sessionStorage.setItem(PANES_KEY, saved(loc('/r/x', [], 'm1')))
    signedInWith(LOCAL, [])
    await open('/sessions/S1')
    expect(pinned.value).toBe(false)
    expect(where()).toEqual(loc('/w/p'))
  })
})

describe('what is kept of it (V11, V12)', () => {
  const both = () => [sessionStorage.getItem(PANES_KEY), localStorage.getItem(PANES_LAST_KEY)]

  it('every change, in both storages', async () => {
    await start()
    expect(both()).toEqual([saved(null), null])
    pinMain()
    expect(both()).toEqual([saved(loc('/w/p')), saved(loc('/w/p'))])
    toggleExpanded(panes.main, '/w/p/a')
    expect(both()[1]).toBe(saved(loc('/w/p', ['/w/p/a'])))
    retargetRoots('local', '/w/p', '/w/n')
    expect(both()[0]).toBe(saved(loc('/w/n', ['/w/n/a'])))
    setRoot(panes.main, '~')
    await settle()
    expect(both()[0]).toBe(saved(loc('/home/u')))
    unpinMain()
    expect(both()).toEqual([saved(null), saved(null)])
  })

  it('a new window starts from the last one; one with its own keeps its own', async () => {
    localStorage.setItem(PANES_LAST_KEY, saved(loc('/w/last')))
    await start()
    expect(pinned.value).toBe(true)
    expect(where()).toEqual(loc('/w/last'))

    // Another window pinned elsewhere, then unpinned.
    localStorage.setItem(PANES_LAST_KEY, saved(null))
    await reload('/sessions/S1')
    expect(where()).toEqual(loc('/w/last'))
    unpinMain()
    localStorage.setItem(PANES_LAST_KEY, saved(loc('/w/other')))
    await reload('/sessions/S1')
    expect(pinned.value).toBe(false)
  })

  it('signing out forgets it; locking does not', async () => {
    answer('POST /api/auth/logout', { status: 204 })
    await start()
    pinMain()
    setRoot(panes.main, '/w/x')
    lockNow()
    await settle()
    await unlock()
    expect(pinned.value).toBe(true)
    expect(where()).toEqual(loc('/w/x'))

    await wrapper.get('[data-test=sign-out]').trigger('click')
    await settle()
    expect(pinned.value).toBe(false)
    expect(both()).toEqual([null, null])
  })

  it.each([
    ['not JSON', 'not json'],
    ['not an object', '5'],
    ['nothing pinned', '{}'],
    ['no folders open', JSON.stringify({ pinned: { machine: 'local', root: '/w/x' } })],
    ['a root not text', JSON.stringify({ pinned: { machine: 'local', root: 5, expanded: [] } })],
    ['a folder not text', JSON.stringify({ pinned: { machine: 'local', root: '/w', expanded: [1] } })],
  ])('what cannot be read is not pinned: %s', async (_, text) => {
    sessionStorage.setItem(PANES_KEY, text)
    await start()
    expect(pinned.value).toBe(false)
    expect(where()).toEqual(loc('/w/p'))
  })
})

const MANY = Array.from({ length: 200 }, (_, i) => file(`f${i}`))
const marked = () => wrapper.findAll('[data-test=tree-row][data-revealed]').map((r) => r.attributes('data-path'))

describe("a file's tab, the list pinned (V13)", () => {
  it('marks the file, and scrolls only when not pinned', async () => {
    give(LIST('/w/p'), page('/w/p', MANY, { parent: '/w' }))
    await start()
    pinMain()
    await openTab('/w/p/f5')
    expect(marked()).toEqual(['/w/p/f5'])
    await openTab('/w/p/f150')
    expect(tree().scrollTop).toBe(0)
    await scrollTree(140 * 28)
    expect(marked()).toEqual(['/w/p/f150'])

    await scrollTree(0)
    await go('/sessions/S1')
    unpinMain()
    await openTab('/w/p/f150')
    expect(tree().scrollTop).toBeGreaterThan(100 * 28)
  })

  it('in a folder closed, changes nothing; marked once it is open', async () => {
    give(LIST('/w/p'), page('/w/p', [dir('a'), file('b')], { parent: '/w' }))
    give(LIST('/w/p/a'), page('/w/p/a', MANY, { parent: '/w/p' }))
    await start()
    pinMain()
    await openTab('/w/p/a/f3')
    expect(where()).toEqual(loc('/w/p'))
    expect(marked()).toEqual([])
    toggleExpanded(panes.main, '/w/p/a')
    await settle()
    expect(marked()).toEqual(['/w/p/a/f3'])
    expect(tree().scrollTop).toBe(0)
  })
})

describe("a file's path typed, the list pinned (V14)", () => {
  async function type(path: string) {
    await wrapper.get('[data-test=panel-path]').setValue(path)
    await wrapper.get('[data-test=panel-path]').trigger('keydown', { key: 'Enter' })
    await settle()
  }

  it('scrolls to it, however late its folder comes', async () => {
    const slow = later()
    give(LIST('/w/x'), slow.reply)
    kinds['/w/x/f150'] = 'file'
    await start()
    pinMain()
    await type('/w/x/f150')
    expect(activeTab.value).toMatchObject({ kind: 'file', path: '/w/x/f150' })
    expect(where()).toEqual(loc('/w/x'))
    slow.give(page('/w/x', MANY, { parent: '/w' }))
    await settle()
    expect(tree().scrollTop).toBeGreaterThan(100 * 28)
    expect(marked()).toEqual(['/w/x/f150'])
    expect(pinned.value).toBe(true)
  })

  it('and again when it is marked already but not in view', async () => {
    give(LIST('/w/p'), page('/w/p', MANY, { parent: '/w' }))
    kinds['/w/p/f150'] = 'file'
    await start()
    pinMain()
    await openTab('/w/p/f150')
    expect(tree().scrollTop).toBe(0)
    for (let i = 0; i < 2; i++) {
      await type('/w/p/f150')
      expect(tree().scrollTop).toBeGreaterThan(100 * 28)
      await scrollTree(0)
    }
  })
})

const closeAndOpen = async () => {
  closeRightPanel()
  await settle()
  expect(byTest('tree').exists()).toBe(false)
  openRightPanel()
  await settle()
}
const act = async (type: string, on: Element = tree()) => {
  on.dispatchEvent(new Event(type, { bubbles: true }))
  await settle()
}

describe('the panel closed and opened (V15)', () => {
  it('pinned, scrolled as it was; not pinned, at the top; another root, at its top', async () => {
    give(LIST('/w/p'), page('/w/p', MANY, { parent: '/w' }))
    give(LIST('/w/x'), page('/w/x', MANY, { parent: '/w' }))
    await start()
    await scrollTree(840)
    await closeAndOpen()
    expect(tree().scrollTop).toBe(0)
    expect(panes.main.scrollTop).toBe(0)

    await scrollTree(840)
    pinMain()
    await closeAndOpen()
    expect(tree().scrollTop).toBe(840)
    expect(panes.main.scrollTop).toBe(840)

    setRoot(panes.main, '/w/x')
    await settle()
    expect(tree().scrollTop).toBe(0)
    await closeAndOpen()
    expect(tree().scrollTop).toBe(0)

    // Moved while closed.
    await scrollTree(840)
    closeRightPanel()
    await settle()
    setRoot(panes.main, '/w/p')
    openRightPanel()
    await settle()
    expect(tree().scrollTop).toBe(0)
  })

  it("a file's path typed: gone back to where the user scrolled since, not to the file", async () => {
    give(LIST('/w/p'), page('/w/p', MANY, { parent: '/w' }))
    kinds['/w/p/f150'] = 'file'
    await start()
    pinMain()
    await wrapper.get('[data-test=panel-path]').setValue('/w/p/f150')
    await wrapper.get('[data-test=panel-path]').trigger('keydown', { key: 'Enter' })
    await settle()
    expect(tree().scrollTop).toBeGreaterThan(100 * 28)
    await scrollTree(280)
    await closeAndOpen()
    expect(tree().scrollTop).toBe(280)
  })

  it('closed before its folder was read, it opens at the file typed', async () => {
    const slow = later()
    give(LIST('/w/x'), slow.reply)
    kinds['/w/x/f150'] = 'file'
    await start()
    pinMain()
    await wrapper.get('[data-test=panel-path]').setValue('/w/x/f150')
    await wrapper.get('[data-test=panel-path]').trigger('keydown', { key: 'Enter' })
    await settle()
    closeRightPanel()
    await settle()
    slow.give(page('/w/x', MANY, { parent: '/w' }))
    await settle()
    openRightPanel()
    await settle()
    expect(tree().scrollTop).toBeGreaterThan(100 * 28)
  })

  it('behind the transfers list, nothing is scrolled or noted; back, it is where it was', async () => {
    give(LIST('/w/p'), page('/w/p', [dir('a'), ...MANY], { parent: '/w' }))
    give(LIST('/w/p/a'), page('/w/p/a', [file('x'), file('y')], { parent: '/w/p' }))
    await start()
    pinMain()
    await scrollTree(840)
    await wrapper.get('[data-test=transfers-button]').trigger('click')
    await settle()
    // As a browser has it without a layout.
    tree().scrollTop = 0
    await act('scroll')
    toggleExpanded(panes.main, '/w/p/a')
    await settle()
    expect(panes.main.scrollTop).toBe(840)
    await wrapper.get('[data-test=transfers-back]').trigger('click')
    await settle()
    expect(tree().scrollTop).toBe(840)
  })
})

describe('locked and unlocked (V16, V16a)', () => {
  const BIG = '/w/p/big'
  const PAGE = 2000
  const bigPage = (offset: number, total = 5000) => {
    const names = Array.from({ length: Math.min(PAGE, total - offset) }, (_, i) =>
      file(`b${String(offset + i).padStart(4, '0')}`),
    )
    const p = page(BIG, names, { parent: '/w/p' })
    return { ...p, body: { ...p.body, total, offset } }
  }
  const asked = (offset: number) => listed(LIST(BIG, offset))
  /** The row at the top once scrolled there: `f50`, below the 4000 items of `big` read. */
  const TOP = (1 + 4000 + 1 + 50) * 28

  /** `big` open with 4000 of its 5000 items read, scrolled below it; pinned or not. */
  async function scrolled(pin = true) {
    give(LIST('/w/p'), page('/w/p', [dir('big'), ...MANY], { parent: '/w' }))
    give(LIST(BIG), bigPage(0))
    give(LIST(BIG, PAGE), bigPage(PAGE))
    give(LIST(BIG, 2 * PAGE), bigPage(2 * PAGE))
    await start()
    if (pin) pinMain()
    toggleExpanded(panes.main, BIG)
    await settle()
    await scrollTree((1 + PAGE) * 28 - 700)
    expect(folderOf('local', BIG)).toMatchObject({ status: 'ready', total: 5000 })
    await scrollTree(TOP)
    calls.length = 0
  }
  async function lockAndUnlock() {
    lockNow()
    await settle()
    expect(folderOf('local', BIG)).toBe(undefined)
    await unlock()
  }

  it('reads as many items as before, and only then is back', async () => {
    await scrolled()
    const second = later()
    give(LIST(BIG, PAGE), second.reply)
    await lockAndUnlock()
    expect([asked(0), asked(PAGE)]).toEqual([1, 1])
    // On the way: where the browser stops for now is not its place.
    tree().scrollTop = 5000
    await act('scroll')
    expect(panes.main.scrollTop).toBe(TOP)
    second.give(bigPage(PAGE))
    await settle()
    expect(tree().scrollTop).toBe(TOP)
    expect(wrapper.find(`[data-index="${TOP / 28}"]`).attributes('data-path')).toBe('/w/p/f50')
    expect([asked(0), asked(PAGE), asked(2 * PAGE)]).toEqual([1, 1, 0])
    // Back: what the user scrolls to counts again.
    await scrollTree(560)
    expect(panes.main.scrollTop).toBe(560)
  })

  it('locked again on the way, it still reads as many as at first', async () => {
    await scrolled()
    give(LIST(BIG, PAGE), 'pending')
    await lockAndUnlock()
    give(LIST(BIG, PAGE), bigPage(PAGE))
    await lockAndUnlock()
    expect(folderOf('local', BIG)).toMatchObject({ entries: { length: 4000 } })
    expect(tree().scrollTop).toBe(TOP)
  })

  it('changed between two pages, it is read again to as many', async () => {
    await scrolled()
    const changed = (p: ReturnType<typeof bigPage>) => ({ ...p, body: { ...p.body, mtime: 2 } })
    give(LIST(BIG), bigPage(0), changed(bigPage(0)))
    give(LIST(BIG, PAGE), changed(bigPage(PAGE)))
    await lockAndUnlock()
    expect(folderOf('local', BIG)).toMatchObject({ mtime: 2, entries: { length: 4000 } })
    expect(tree().scrollTop).toBe(TOP)
  })

  it('shorter by now, all of it is enough', async () => {
    await scrolled()
    give(LIST(BIG), bigPage(0, 1000))
    await lockAndUnlock()
    expect(asked(PAGE)).toBe(0)
    await scrollTree(280)
    expect(panes.main.scrollTop).toBe(280)
  })

  it('a page that cannot be read says so with Retry, and ends it', async () => {
    await scrolled()
    give(LIST(BIG, PAGE), error(400, 'DIR_UNREADABLE', 'Cannot open that folder.'))
    await lockAndUnlock()
    expect(asked(PAGE)).toBe(1)
    await scrollTree((1 + PAGE) * 28 - 280)
    expect(byTest('tree-error').text()).toContain('Cannot open that folder.')
    expect(byTest('tree-retry').exists()).toBe(true)
    expect(panes.main.scrollTop).toBe((1 + PAGE) * 28 - 280)
  })

  it.each(['wheel', 'touchmove', 'keydown', 'pointerdown'])(
    'the user scrolling (%s) ends it: nothing more is read, nothing moves',
    async (type) => {
      await scrolled()
      const first = later()
      give(LIST(BIG), first.reply)
      await lockAndUnlock()
      tree().scrollTop = 0
      await act(type)
      await act('scroll')
      expect(panes.main.scrollTop).toBe(0)
      first.give(bigPage(0))
      await settle()
      expect(tree().scrollTop).toBe(0)
      expect(asked(PAGE)).toBe(0)
    },
  )

  it('a press on a row, or the tree scrolling by itself, does not', async () => {
    await scrolled()
    const first = later()
    give(LIST(BIG), first.reply)
    await lockAndUnlock()
    tree().scrollTop = 0
    await act('scroll')
    await act('pointerdown', wrapper.get('[data-test=tree-row]').element)
    first.give(bigPage(0))
    await settle()
    expect(tree().scrollTop).toBe(TOP)
    expect(asked(PAGE)).toBe(1)
  })

  it('a folder closed on the way is not read on', async () => {
    await scrolled()
    const first = later()
    give(LIST(BIG), first.reply)
    await lockAndUnlock()
    toggleExpanded(panes.main, BIG)
    toggleExpanded(panes.main, BIG)
    first.give(bigPage(0))
    await settle()
    expect(asked(PAGE)).toBe(0)
  })

  it('not pinned, only the first page is read, from the top', async () => {
    await scrolled(false)
    await lockAndUnlock()
    expect([asked(0), asked(PAGE)]).toEqual([1, 0])
    expect(tree().scrollTop).toBe(0)
  })
})
