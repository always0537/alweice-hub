// The folders of the files panel's tree (PRD-37 C5): pages, a folder changed between pages, late
// answers, and the rows the tree shows.
import { beforeEach, describe, expect, it } from 'vitest'
import { flushPromises } from '@vue/test-utils'
import type { DirEntry } from '../src/files/api'
import {
  dropFoldersOutside,
  folderOf,
  loadFolder,
  loadMore,
  refreshFolder,
  rekeyFolder,
  resetTree,
  rowsOf,
  treeState,
} from '../src/files/tree'
import { pathKey } from '../src/files/path'
import { mergePlaces } from '../src/files/places'
import { answer, calls, error, later, useFakeCore } from './harness'

useFakeCore()

beforeEach(() => resetTree())

const list = (path: string, offset = 0, m = 'local') =>
  `GET ${m === 'local' ? '' : `/api/machines/${m}`}/api/files/list?path=${encodeURIComponent(path)}&offset=${offset}`

const files = (from: number, to: number): DirEntry[] =>
  Array.from({ length: to - from }, (_, i) => ({
    name: `f${from + i}`,
    kind: 'file' as const,
    hidden: false,
  }))

const page = (
  path: string,
  entries: DirEntry[],
  over: { total?: number; offset?: number; mtime?: number; parent?: string | null } = {},
) => ({
  status: 200,
  body: {
    path,
    parent: over.parent === undefined ? '/' : over.parent,
    roots: ['/'],
    total: over.total ?? entries.length,
    offset: over.offset ?? 0,
    entries,
    mtime: over.mtime ?? 1,
  },
})

const listed = (path: string) =>
  calls.filter((c) => c.method === 'GET' && c.path.startsWith('/api/files/list?path=' + encodeURIComponent(path) + '&')).map((c) => c.path)

const stateOf = (path: string, m = 'local') => treeState.folders.get(pathKey(m, path))
const names = (path: string) => {
  const s = stateOf(path)
  return s?.status === 'ready' ? s.entries.map((e) => e.name) : null
}

describe('pages (V8)', () => {
  it('a big folder comes a page at a time', async () => {
    answer(list('/big'), page('/big', files(0, 2000), { total: 2500 }))
    answer(list('/big', 2000), page('/big', files(2000, 2500), { total: 2500, offset: 2000 }))
    await loadFolder('local', '/big')
    expect(names('/big')).toHaveLength(2000)
    await loadMore('local', '/big')
    expect(listed('/big')).toEqual([
      '/api/files/list?path=%2Fbig&offset=0',
      '/api/files/list?path=%2Fbig&offset=2000',
    ])
    expect(names('/big')).toEqual(files(0, 2500).map((f) => f.name))
    // All there: nothing more to ask for.
    await loadMore('local', '/big')
    expect(listed('/big')).toHaveLength(2)
  })

  it('a folder changed between pages starts over', async () => {
    answer(
      list('/big'),
      page('/big', files(0, 2000), { total: 2500 }),
      page('/big', files(100, 2100), { total: 2600, mtime: 2 }),
    )
    answer(
      list('/big', 2000),
      page('/big', files(2000, 2500), { total: 2600, offset: 2000, mtime: 2 }),
    )
    await loadFolder('local', '/big')
    await loadMore('local', '/big')
    expect(listed('/big')).toEqual([
      '/api/files/list?path=%2Fbig&offset=0',
      '/api/files/list?path=%2Fbig&offset=2000',
      '/api/files/list?path=%2Fbig&offset=0',
    ])
    expect(names('/big')).toEqual(files(100, 2100).map((f) => f.name))
    expect(stateOf('/big')).toMatchObject({ total: 2600, mtime: 2, loadingMore: false })
  })

  it('reading again gets as many items as were shown, and shows them at once', async () => {
    answer(
      list('/big'),
      page('/big', files(0, 2000), { total: 2500 }),
      page('/big', files(0, 2000), { total: 2501, mtime: 2 }),
    )
    const second = later()
    answer(
      list('/big', 2000),
      page('/big', files(2000, 2500), { total: 2500, offset: 2000 }),
      second.reply,
    )
    await loadFolder('local', '/big')
    await loadMore('local', '/big')
    const refreshed = refreshFolder('local', '/big')
    await flushPromises()
    // Still the old one, whole, while the rest is on its way.
    expect(names('/big')).toHaveLength(2500)
    expect(stateOf('/big')).toMatchObject({ mtime: 1 })
    second.give(page('/big', files(2000, 2501), { total: 2501, offset: 2000, mtime: 2 }))
    await refreshed
    expect(names('/big')).toHaveLength(2501)
    expect(stateOf('/big')).toMatchObject({ mtime: 2, total: 2501 })
  })
})

describe('late answers (V9)', () => {
  it('an answer for a folder asked for again is dropped', async () => {
    const slow = later()
    answer(list('/a'), slow.reply, page('/a', [{ name: 'new', kind: 'file', hidden: false }]))
    const first = loadFolder('local', '/a')
    await loadFolder('local', '/a')
    slow.give(page('/a', [{ name: 'old', kind: 'file', hidden: false }]))
    expect(await first).toBe(null)
    expect(names('/a')).toEqual(['new'])
  })

  it('an answer for a folder forgotten meanwhile is dropped', async () => {
    const slow = later()
    answer(list('/a'), slow.reply)
    answer(list('/b', 0, 'm1'), page('/b', [{ name: 'b', kind: 'file', hidden: false }]))
    const first = loadFolder('local', '/a')
    await loadFolder('m1', '/b')
    dropFoldersOutside([{ machine: 'm1', root: '/b', expanded: [] }])
    slow.give(page('/a', [{ name: 'a', kind: 'file', hidden: false }]))
    expect(await first).toBe(null)
    expect(stateOf('/a')).toBe(undefined)
    expect(stateOf('/b', 'm1')).toMatchObject({ status: 'ready' })
  })

  it('an answer after the tree was forgotten is dropped', async () => {
    const slow = later()
    answer(list('/a'), slow.reply)
    const first = loadFolder('local', '/a')
    resetTree()
    slow.give(page('/a', []))
    expect(await first).toBe(null)
    expect(treeState.folders.size).toBe(0)
  })
})

describe('several machines and lists (PRD-43)', () => {
  const named = (name: string): DirEntry => ({ name, kind: 'file', hidden: false })
  const namesOf = (m: string, path: string) => {
    const s = folderOf(m, path)
    return s?.status === 'ready' ? s.entries.map((e) => e.name) : null
  }

  it('keeps the same path of two machines apart, read again one at a time', async () => {
    answer(list('/w'), page('/w', [named('here')]), page('/w', [named('here2')], { mtime: 2 }))
    answer(list('/w', 0, 'm1'), page('/w', [named('there')]))
    await loadFolder('local', '/w')
    await loadFolder('m1', '/w')
    expect(namesOf('local', '/w')).toEqual(['here'])
    expect(namesOf('m1', '/w')).toEqual(['there'])
    const there = folderOf('m1', '/w')
    await refreshFolder('local', '/w')
    expect(namesOf('local', '/w')).toEqual(['here2'])
    expect(folderOf('m1', '/w')).toBe(there)
    expect(calls.filter((c) => c.path.startsWith('/api/machines/m1/'))).toHaveLength(1)
  })

  it('forgets only what no list shows', async () => {
    for (const p of ['/a', '/a/in', '/a/shut']) {
      answer(list(p), page(p, []))
      await loadFolder('local', p)
    }
    for (const p of ['/b', '/b/in', '/b/shut']) {
      answer(list(p, 0, 'm1'), page(p, []))
      await loadFolder('m1', p)
    }
    const a = { machine: 'local', root: '/a', expanded: ['/a/in'] }
    const b = { machine: 'm1', root: '/b', expanded: ['/b/in'] }
    const kept = () => [...treeState.folders.keys()].sort()
    const keysOf = (m: string, ...paths: string[]) => paths.map((p) => pathKey(m, p))
    dropFoldersOutside([a, b])
    expect(kept()).toEqual([...keysOf('local', '/a', '/a/in'), ...keysOf('m1', '/b', '/b/in')])
    const shown = folderOf('local', '/a')
    dropFoldersOutside([a])
    expect(kept()).toEqual(keysOf('local', '/a', '/a/in'))
    expect(folderOf('local', '/a')).toBe(shown)
  })
})

describe('errors', () => {
  it("keeps the core's words, and a forward that timed out can be tried again", async () => {
    answer(list('/gone'), error(404, 'DIR_NOT_FOUND', 'That folder does not exist.'))
    answer(list('/r', 0, 'm1'), { status: 502 })
    expect(await loadFolder('local', '/gone')).toBe(null)
    expect(stateOf('/gone')).toEqual({
      status: 'error',
      code: 'DIR_NOT_FOUND',
      message: 'That folder does not exist.',
      retry: false,
    })
    await loadFolder('m1', '/r')
    expect(stateOf('/r', 'm1')).toMatchObject({
      status: 'error',
      code: 'MACHINE_UNREACHABLE',
      retry: true,
    })
  })

  it('the root read as `~` is kept as its path, not read again', async () => {
    answer(list('~'), page('/home/u', []))
    const read = await loadFolder('local', '~')
    expect(read?.path).toBe('/home/u')
    rekeyFolder('local', '~', '/home/u')
    expect(stateOf('~')).toBe(undefined)
    expect(stateOf('/home/u')).toMatchObject({ status: 'ready', path: '/home/u' })
    expect(listed('~')).toHaveLength(1)
  })
})

describe('rows (V10)', () => {
  const entry = (name: string, kind: 'dir' | 'file' = 'file', hidden = false): DirEntry => ({
    name,
    kind,
    hidden,
  })

  it('the root, an open folder inside it and the rest, in order', async () => {
    answer(
      list('/w/p'),
      page('/w/p', [entry('docs', 'dir'), entry('.env', 'file', true), entry('README.md')]),
    )
    answer(list('/w/p/docs'), page('/w/p/docs', [entry('x.md')]))
    await loadFolder('local', '/w/p')
    await loadFolder('local', '/w/p/docs')
    const rows = rowsOf({ machine: 'local', root: '/w/p', expanded: ['/w/p/docs'] })
    expect(rows).toEqual([
      {
        kind: 'entry',
        key: pathKey('local', '/w/p/docs'),
        path: '/w/p/docs',
        name: 'docs',
        dir: true,
        hidden: false,
        depth: 0,
        expanded: true,
        lock: null,
        inside: undefined,
      },
      {
        kind: 'entry',
        key: pathKey('local', '/w/p/docs/x.md'),
        path: '/w/p/docs/x.md',
        name: 'x.md',
        dir: false,
        hidden: false,
        depth: 1,
        expanded: false,
        lock: null,
        inside: undefined,
      },
      {
        kind: 'entry',
        key: pathKey('local', '/w/p/.env'),
        path: '/w/p/.env',
        name: '.env',
        dir: false,
        hidden: true,
        depth: 0,
        expanded: false,
        lock: null,
        inside: undefined,
      },
      {
        kind: 'entry',
        key: pathKey('local', '/w/p/README.md'),
        path: '/w/p/README.md',
        name: 'README.md',
        dir: false,
        hidden: false,
        depth: 0,
        expanded: false,
        lock: null,
        inside: undefined,
      },
    ])
  })

  it('carries what may not be changed: the page, each item, and where items may go (PRD-38)', async () => {
    answer(list('/h'), {
      status: 200,
      body: {
        ...page('/h', []).body,
        lock: 'inside',
        selfLock: 'hub',
        entries: [
          { name: 'data', kind: 'dir', hidden: false, lock: 'hub', inside: true },
          { name: 'up', kind: 'dir', hidden: false, lock: 'hub', inside: false },
          { name: 'a.txt', kind: 'file', hidden: false, lock: null },
        ],
        total: 3,
      },
    })
    await loadFolder('local', '/h')
    const s = stateOf('/h')
    expect(s?.status === 'ready' && [s.lock, s.selfLock]).toEqual(['inside', 'hub'])
    const rows = rowsOf({ machine: 'local', root: '/h', expanded: [] })
    expect(rows.map((r) => r.kind === 'entry' && [r.name, r.lock, r.inside])).toEqual([
      ['data', 'hub', true],
      ['up', 'hub', false],
      ['a.txt', null, undefined],
    ])
  })

  it('loading, empty, an error and more to come', async () => {
    answer(
      list('/w/p'),
      page('/w/p', [entry('a', 'dir'), entry('b', 'dir'), entry('c', 'dir'), entry('d', 'dir')], {
        total: 9,
      }),
    )
    answer(list('/w/p/b'), page('/w/p/b', []))
    answer(list('/w/p/c'), error(400, 'DIR_UNREADABLE', 'Cannot open that folder.'))
    answer(list('/w/p/a'), 'pending')
    await loadFolder('local', '/w/p')
    void loadFolder('local', '/w/p/a')
    await loadFolder('local', '/w/p/b')
    await loadFolder('local', '/w/p/c')
    const rows = rowsOf({
      machine: 'local',
      root: '/w/p',
      expanded: ['/w/p/a', '/w/p/b', '/w/p/c', '/w/p/d'],
    })
    expect(rows.map((r) => [r.kind, r.depth, r.kind === 'entry' ? r.name : ''])).toEqual([
      ['entry', 0, 'a'],
      ['loading', 1, ''],
      ['entry', 0, 'b'],
      ['empty', 1, ''],
      ['entry', 0, 'c'],
      ['error', 1, ''],
      // Open, not read yet: the tree reads it as it shows.
      ['entry', 0, 'd'],
      ['loading', 1, ''],
      ['more', 0, ''],
    ])
    expect(rows[5]).toMatchObject({ message: 'Cannot open that folder.', retry: false })
  })

  it('a root not read yet is loading, an empty one says so', async () => {
    expect(rowsOf({ machine: 'local', root: '/w', expanded: [] })).toEqual([
      { kind: 'loading', key: `loading:${pathKey('local', '/w')}`, folder: '/w', depth: 0 },
    ])
    answer(list('/w'), page('/w', []))
    await loadFolder('local', '/w')
    expect(rowsOf({ machine: 'local', root: '/w', expanded: [] }).map((r) => r.kind)).toEqual([
      'empty',
    ])
  })
})

describe('Places as one list (mergePlaces)', () => {
  const f = (path: string, used: number) => ({ path, used })

  it('each folder once at its latest use, newest first, without home, at most ten', () => {
    const lists = [
      [f('/w/a', 5), f('/home/u', 9), f('/w/c/', 1)],
      [f('/w/a', 7), f('/w/b', 6), f('/w/c', 1), ...Array.from({ length: 10 }, (_, i) => f(`/w/x${i}`, 0))],
    ]
    expect(mergePlaces('local', '/home/u', lists)).toEqual([
      f('/w/a', 7),
      f('/w/b', 6),
      f('/w/c/', 1),
      ...Array.from({ length: 7 }, (_, i) => f(`/w/x${i}`, 0)),
    ])
    expect(mergePlaces('local', null, [[f('/home/u', 2)], []])).toEqual([f('/home/u', 2)])
  })
})
