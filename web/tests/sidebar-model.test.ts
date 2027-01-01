import { describe, expect, it } from 'vitest'
import type { Schedule, Session, SessionFolder, Terminal } from '../src/api'
import {
  buildMachines,
  buildTree,
  keysStillThere,
  placeOf,
  placeOfSchedule,
  type Filter,
  type Prefs,
  type Project,
  type StatusGroup,
  type TerminalCard,
  type Tree,
} from '../src/components/sidebar/model'
import { aSchedule, aTerminal, sessionOf } from './harness'

const CROCKFORD = '0123456789ABCDEFGHJKMNPQRSTVWXYZ'
const BASE_MS = 1_765_000_000_000

function ulid(n: number): string {
  let ms = BASE_MS + n * 1000
  let time = ''
  for (let i = 0; i < 10; i++) {
    time = CROCKFORD[ms % 32]! + time
    ms = Math.floor(ms / 32)
  }
  return time + String(n).padStart(16, '0')
}

const at = (n: number) => BASE_MS / 1000 + n

function repoFolder(
  cwd: string,
  repoKey: string,
  name: string,
  kind: 'main' | 'worktree',
  branch: string | null,
  over: Partial<SessionFolder> = {},
): SessionFolder {
  return {
    key: cwd,
    kind,
    repo: { key: repoKey, name, root: `/r/${name}` },
    subpath: null,
    branch,
    head: branch === null ? 'abc1234' : null,
    gitError: null,
    missing: false,
    ...over,
  }
}

function plainFolder(cwd: string, kind: 'plain' | 'unknown' = 'plain'): SessionFolder {
  return {
    key: cwd,
    kind,
    repo: null,
    subpath: null,
    branch: null,
    head: null,
    gitError: null,
    missing: false,
  }
}

const s = (n: number, folder: SessionFolder, over: Partial<Session> = {}): Session =>
  sessionOf(ulid(n), { cwd: folder.key, folder, state: 'running', ...over })

const P: Prefs = { groupBy: 'project', sortBy: 'added', collapsed: [], expanded: [] }
const S: Prefs = { groupBy: 'status', sortBy: 'added', collapsed: [], expanded: [] }
const ALL: Filter = { query: '' }

const projects = (sessions: Session[], prefs = P, filter = ALL, open: string | null = null) =>
  buildTree(sessions, open === null ? null : new Set([open]), prefs, filter).groups as Project[]
const statusGroups = (sessions: Session[], prefs = S, filter = ALL, open: string | null = null) =>
  buildTree(sessions, open === null ? null : new Set([open]), prefs, filter).groups as StatusGroup[]
const ids = (cards: { session: Session }[]) => cards.map((c) => c.session.id)

const MAIN = repoFolder('/r/app', 'R1', 'app', 'main', 'main')
const WT1 = repoFolder('/w/app-feat-x', 'R1', 'app', 'worktree', 'feat-x')
const WT2 = repoFolder('/w/app-fix-y', 'R1', 'app', 'worktree', 'fix-y')
const WEB = repoFolder('/r/app/web', 'R1', 'app', 'main', 'main', { subpath: 'web' })
const OTHER = repoFolder('/r/tool', 'R2', 'tool', 'main', 'master')
const NOTES = plainFolder('/home/me/notes')

describe('project mode', () => {
  it('worktrees go under their repo', () => {
    const [p, ...rest] = projects([s(3, MAIN), s(2, WT1), s(1, WT2)])
    expect(rest).toEqual([])
    expect(p!.key).toBe('pj:R1')
    expect(p!.name).toBe('app')
    expect(p!.single).toBeNull()
    expect(p!.title).toBe('app')
    expect(p!.workspaces.map((w) => [w.key, w.icon, w.label])).toEqual([
      ['ws:/r/app', 'main', 'main'],
      ['ws:/w/app-feat-x', 'worktree', 'feat-x'],
      ['ws:/w/app-fix-y', 'worktree', 'fix-y'],
    ])
  })

  it('one workspace has no middle layer', () => {
    const [main] = projects([s(1, MAIN), s(2, MAIN)])
    expect(main!.single).toMatchObject({ icon: 'main', label: 'main' })
    expect(main!.single!.cards).toHaveLength(2)
    expect(main!.workspaces).toEqual([])
    expect(main!.title).toBe('app · main')

    const [wt] = projects([s(1, WT1)])
    expect(wt!.single!.icon).toBe('worktree')
    expect(wt!.title).toBe('app · feat-x')

    const [web] = projects([s(1, WEB)])
    expect(web!.single!.label).toBe('web · main')
    expect(web!.title).toBe('app/web · main')

    const [plain] = projects([s(1, NOTES)])
    expect(plain!.title).toBe('notes')

    const [detached] = projects([s(1, repoFolder('/r/app', 'R1', 'app', 'main', null))])
    expect(detached!.title).toBe('app · detached @ abc1234')
  })

  it('a subfolder is a workspace of its own', () => {
    const [p] = projects([s(4, MAIN), s(3, WEB), s(2, MAIN), s(1, WEB)])
    expect(p!.single).toBeNull()
    const [root, web] = p!.workspaces
    expect(root!.label).toBe('main')
    expect(ids(root!.cards)).toEqual([ulid(4), ulid(2)])
    expect(web!.label).toBe('web · main')
    expect(web!.icon).toBe('main')
    expect(ids(web!.cards)).toEqual([ulid(3), ulid(1)])

    const wtWeb = repoFolder('/w/app-feat-x/web', 'R1', 'app', 'worktree', 'feat-x', {
      subpath: 'web',
    })
    const [q] = projects([s(2, WT1), s(1, wtWeb)])
    expect(q!.workspaces.map((w) => [w.icon, w.label])).toEqual([
      ['worktree', 'feat-x'],
      ['worktree', 'web · feat-x'],
    ])
  })

  it('plain and unknown folders are projects of their own', () => {
    const unknown = plainFolder('C:\\work\\scratch', 'unknown')
    const tree = buildTree([s(2, NOTES), s(1, unknown)], null, P, ALL)
    const [notes, scratch] = tree.groups as Project[]
    expect(notes!.key).toBe('pj:/home/me/notes')
    expect(notes!.name).toBe('notes')
    expect(notes!.single).toMatchObject({ icon: 'folder', label: 'notes' })
    expect(scratch!.key).toBe('pj:C:\\work\\scratch')
    expect(scratch!.name).toBe('scratch')
    expect(scratch!.single).toMatchObject({ icon: 'folder', label: 'scratch' })
    expect(notes!.single!.cards[0]!.where).toBe('notes')
    expect(scratch!.single!.cards[0]!.where).toBe('scratch')
  })

  it('detached, unreadable and missing workspaces', () => {
    const detached = repoFolder('/r/app', 'R1', 'app', 'main', null)
    const broken = repoFolder('/w/app-b', 'R1', 'app', 'worktree', 'b', { gitError: 'fatal: x' })
    const gone = repoFolder('/w/app-gone', 'R1', 'app', 'worktree', 'gone', { missing: true })
    const fine = WT1
    const [p] = projects([s(4, detached), s(3, broken), s(2, gone), s(1, fine)])
    const [d, b, g, f] = p!.workspaces
    expect(d!.label).toBe('detached @ abc1234')
    expect(d!.tip).toContain('/r/app')
    expect(d!.tip).toContain('Not on any branch')
    expect(b!.gitUnreadable).toBe(true)
    expect(b!.label).toBe('b')
    expect(b!.tip).toBe("Can't read git: fatal: x")
    expect(g!.missing).toBe(true)
    expect(g!.newIn).toBe('/w/app-gone')
    expect(f).toMatchObject({ tip: '/w/app-feat-x', gitUnreadable: false, missing: false })
  })

  it('same names get a hint', () => {
    const a = repoFolder('/a/x/app', 'RA', 'app', 'main', 'main', {
      repo: { key: 'RA', name: 'app', root: '/a/x/app' },
    })
    const b = repoFolder('/b/y/app', 'RB', 'app', 'main', 'main', {
      repo: { key: 'RB', name: 'app', root: '/b/y/app' },
    })
    const list = [s(3, a, { title: 'alpha' }), s(2, b, { title: 'beta' }), s(1, OTHER)]
    const [pa, pb, other] = projects(list)
    expect([pa!.name, pa!.hint]).toEqual(['app', 'x'])
    expect([pb!.name, pb!.hint]).toEqual(['app', 'y'])
    expect(other!.hint).toBeNull()

    const found = projects(list, P, { query: 'beta' })
    expect(found.map((p) => [p.key, p.hint])).toEqual([['pj:RB', 'y']])

    const n1 = plainFolder('/m/one/notes')
    const n2 = plainFolder('/m/two/notes')
    expect(projects([s(2, n1), s(1, n2)]).map((p) => p.hint)).toEqual(['one', 'two'])
  })
})

describe('sorting', () => {
  it('added order ignores activity', () => {
    const list = [s(6, MAIN), s(5, OTHER), s(4, WT1), s(3, NOTES), s(2, MAIN), s(1, WT1)]
    const before = buildTree(list, null, P, ALL)
    expect(before.order).toEqual([ulid(6), ulid(2), ulid(4), ulid(1), ulid(5), ulid(3)])
    const [app] = before.groups as Project[]
    expect(app!.workspaces.map((w) => w.key)).toEqual(['ws:/r/app', 'ws:/w/app-feat-x'])

    const busy = list.map((x, i) => ({
      ...x,
      state: i % 2 ? ('waiting' as const) : ('ended' as const),
      turnRunning: i % 2 === 1,
      attention: i === 3 ? ('failed' as const) : null,
      updatedAt: x.updatedAt + 1000 * (6 - i),
      lastSentAt: at(100 - i),
    }))
    expect(buildTree(busy, null, P, ALL).order).toEqual(before.order)
    expect(buildTree([...busy].reverse(), null, P, ALL).order).toEqual(before.order)
  })

  it('last sent moves only on a send', () => {
    const L: Prefs = { ...P, sortBy: 'lastSent' }
    const list = [
      s(6, OTHER, { lastSentAt: at(50) }),
      s(5, MAIN),
      s(4, MAIN, { lastSentAt: at(10) }),
      s(3, WT1, { lastSentAt: at(20) }),
      s(2, WT1),
      s(1, NOTES),
    ]
    const before = buildTree(list, null, L, ALL)
    expect(before.order).toEqual([ulid(6), ulid(3), ulid(2), ulid(4), ulid(5), ulid(1)])

    const sent = list.map((x) => (x.id === ulid(2) ? { ...x, lastSentAt: at(90) } : x))
    const after = buildTree(sent, null, L, ALL)
    expect(after.order).toEqual([ulid(2), ulid(3), ulid(4), ulid(5), ulid(6), ulid(1)])
    const [app] = after.groups as Project[]
    expect(app!.workspaces[0]!.key).toBe('ws:/w/app-feat-x')
    expect(ids(app!.workspaces[0]!.cards)).toEqual([ulid(2), ulid(3)])

    const finished = list.map((x) =>
      x.id === ulid(1) ? { ...x, attention: 'done' as const, state: 'ended' as const } : x,
    )
    expect(buildTree(finished, null, L, ALL).order).toEqual(before.order)

    const tie = [s(2, NOTES, { lastSentAt: at(5) }), s(3, NOTES, { lastSentAt: at(5) })]
    expect(buildTree(tie, null, L, ALL).order).toEqual([ulid(3), ulid(2)])
    const later = [s(7, NOTES), s(3, NOTES, { lastSentAt: at(5) })]
    expect(buildTree(later, null, L, ALL).order).toEqual([ulid(7), ulid(3)])
  })

  it('takes an id that is not a ULID as added at time 0', () => {
    const L: Prefs = { ...P, sortBy: 'lastSent' }
    const odd = sessionOf('S1', { cwd: NOTES.key, folder: NOTES })
    const tree = buildTree([odd, s(1, NOTES)], null, L, ALL)
    expect(tree.order).toEqual([ulid(1), 'S1'])
  })
})

describe('pinned and filters', () => {
  it('pinned cards leave their group', () => {
    const list = [
      s(5, MAIN, { pinnedAt: at(1) }),
      s(4, WT1, { pinnedAt: at(3), lastSentAt: at(99) }),
      s(3, MAIN),
      s(2, OTHER, { lastSentAt: at(20) }),
      s(1, WT1, { lastSentAt: at(10) }),
    ]
    for (const sortBy of ['added', 'lastSent'] as const) {
      const tree = buildTree(list, null, { ...P, sortBy }, ALL)
      expect(ids(tree.pinned!.cards)).toEqual([ulid(4), ulid(5)])
      expect(tree.pinned!.cards.every((c) => c.showWhere)).toBe(true)
      expect(tree.pinned!.key).toBe('pinned')
      const rest = (tree.groups as Project[]).flatMap((p) =>
        (p.single ? [p.single] : p.workspaces).flatMap((w) => ids(w.cards)),
      )
      expect(rest).not.toContain(ulid(4))
      expect(rest).not.toContain(ulid(5))
      if (sortBy === 'lastSent') {
        expect((tree.groups as Project[]).map((p) => p.key)).toEqual(['pj:R2', 'pj:R1'])
        expect((tree.groups as Project[])[1]!.workspaces.map((w) => w.key)).toEqual([
          'ws:/w/app-feat-x',
          'ws:/r/app',
        ])
      }
    }
    const twins = [s(1, MAIN, { pinnedAt: at(1) }), s(2, MAIN, { pinnedAt: at(1) })]
    const same = buildTree(twins, null, P, ALL)
    expect(ids(same.pinned!.cards)).toEqual([ulid(2), ulid(1)])
    expect(buildTree([s(1, MAIN)], null, P, ALL).pinned).toBeNull()
  })

  it('search applies before grouping', () => {
    const list = [
      s(6, MAIN, { state: 'waiting', pinnedAt: at(1) }),
      s(5, MAIN, { state: 'waiting' }),
      s(4, WT1, { turnRunning: true }),
      s(3, OTHER, { state: 'waiting' }),
      s(2, NOTES),
      s(1, WT1, { pinnedAt: at(2) }),
    ]
    const inMain = buildTree(list, null, P, { query: '/r/app' })
    expect(ids(inMain.pinned!.cards)).toEqual([ulid(6)])
    const mp = inMain.groups as Project[]
    expect(mp.map((p) => p.key)).toEqual(['pj:R1'])
    expect(mp[0]!.single!.key).toBe('ws:/r/app')
    expect(ids(mp[0]!.single!.cards)).toEqual([ulid(5)])

    const byBranch = buildTree(list, null, P, { query: '  FEAT-X ' })
    expect(ids(byBranch.pinned!.cards)).toEqual([ulid(1)])
    expect((byBranch.groups as Project[]).map((p) => ids(p.single!.cards))).toEqual([[ulid(4)]])
    const elsewhere = s(9, repoFolder('/w/wt3', 'R1', 'app', 'worktree', 'feat-z'))
    const onlyBranch = buildTree([elsewhere, ...list], null, P, { query: 'FEAT-Z' })
    expect((onlyBranch.groups as Project[]).map((p) => ids(p.single!.cards))).toEqual([[ulid(9)]])

    const q = (query: string) =>
      buildTree(list, null, S, { query }).groups.flatMap((g) => ids((g as StatusGroup).cards))
    expect(q(`title ${ulid(3)}`.toUpperCase())).toEqual([ulid(3)])
    expect(q('/HOME/ME')).toEqual([ulid(2)])
    expect(q('work')).toHaveLength(4)
    expect(q('nothing like it')).toEqual([])
    expect(buildTree(list, null, S, { query: 'nothing' }).pinned).toBeNull()
  })

  it('counts and worst status', () => {
    const list = [
      s(6, MAIN, { state: 'running' }),
      s(5, MAIN, { state: 'waiting' }),
      s(4, WT1, { state: 'ended' }),
      s(3, WT1, { state: 'running', attention: 'failed' }),
      s(2, OTHER, { pinnedAt: at(1), state: 'ended' }),
      s(1, OTHER, { pinnedAt: at(2), state: 'running', turnRunning: true }),
    ]
    const collapsed = ['pj:R1', 'ws:/w/app-feat-x', 'pinned']
    const tree = buildTree(list, null, { ...P, collapsed }, ALL)
    const [app] = tree.groups as Project[]
    expect(app).toMatchObject({ collapsed: true, count: 4, worst: 'waiting' })
    const [main, wt] = app!.workspaces
    expect(main).toMatchObject({ collapsed: false, count: 2, worst: 'waiting' })
    expect(wt).toMatchObject({ collapsed: true, count: 2, worst: 'failed' })
    expect(tree.pinned).toMatchObject({ collapsed: true, count: 2, worst: 'working' })

    const filtered = buildTree(list, null, { ...P, collapsed }, { query: 'feat-x' })
    expect((filtered.groups as Project[])[0]).toMatchObject({ count: 2, worst: 'failed' })

    const groups = buildTree(list, null, { ...S, collapsed: ['st:idle'] }, ALL)
      .groups as StatusGroup[]
    expect(groups.map((g) => [g.key, g.count, g.collapsed])).toEqual([
      ['st:waiting', 1, false],
      ['st:failed', 1, false],
      ['st:idle', 1, true],
      ['st:ended', 1, false],
    ])
  })

  it('background sits between working and idle', () => {
    const work = [{ id: 'a1', kind: 'subagent' as const, description: '', startedAt: null }]
    const idle = s(3, MAIN)
    const bg = s(2, MAIN, { background: work })
    const busy = s(1, OTHER, { turnRunning: true, background: work })
    expect(ids(statusGroups([idle, bg, busy]).flatMap((g) => g.cards))).toEqual([
      ulid(1),
      ulid(2),
      ulid(3),
    ])
    expect(statusGroups([idle, bg, busy]).map((g) => g.status)).toEqual([
      'working',
      'background',
      'idle',
    ])

    expect(projects([idle, bg])[0]).toMatchObject({ worst: 'background' })
    const both = [s(5, MAIN, { turnRunning: true }), s(4, MAIN, { background: work })]
    expect(projects(both)[0]).toMatchObject({ worst: 'working' })
  })
})

describe('status mode', () => {
  it('status mode groups by status', () => {
    const detached = repoFolder('/r/app', 'R1', 'app', 'main', null)
    const list = [
      s(7, WEB, { state: 'ended' }),
      s(6, NOTES, { state: 'running', attention: 'done' }),
      s(5, detached, { state: 'waiting' }),
      s(4, WT1, { state: 'running', turnRunning: true }),
      s(3, OTHER, { state: 'ended' }),
      s(2, MAIN, { state: 'running' }),
      s(1, WT1, { state: 'running', attention: 'failed' }),
    ]
    const groups = statusGroups(list)
    expect(groups.map((g) => [g.key, g.status, ids(g.cards)])).toEqual([
      ['st:waiting', 'waiting', [ulid(5)]],
      ['st:failed', 'failed', [ulid(1)]],
      ['st:done', 'done', [ulid(6)]],
      ['st:working', 'working', [ulid(4)]],
      ['st:idle', 'idle', [ulid(2)]],
      ['st:ended', 'ended', [ulid(7), ulid(3)]],
    ])
    const where = Object.fromEntries(
      groups.flatMap((g) => g.cards.map((c) => [c.session.id, [c.showWhere, c.where]])),
    )
    expect(where[ulid(7)]).toEqual([true, 'app/web · main'])
    expect(where[ulid(6)]).toEqual([true, 'notes'])
    expect(where[ulid(5)]).toEqual([true, 'app · detached @ abc1234'])
    expect(where[ulid(4)]).toEqual([true, 'app · feat-x'])
    expect(where[ulid(3)]).toEqual([true, 'tool · master'])

    const ended = [s(9, MAIN, { state: 'ended' }), s(8, WT1, { state: 'ended' }), ...list]
    const L: Prefs = { ...S, sortBy: 'lastSent' }
    const withSend = ended.map((x) => (x.id === ulid(3) ? { ...x, lastSentAt: at(500) } : x))
    const endedIds = (list: Session[]) => ids(statusGroups(list, L).at(-1)!.cards)
    expect(endedIds(withSend)).toEqual([ulid(3), ulid(9), ulid(8), ulid(7)])
    const moved = withSend.map((x) => (x.id === ulid(8) ? { ...x, state: 'waiting' as const } : x))
    expect(endedIds(moved)).toEqual([ulid(3), ulid(9), ulid(7)])
    expect(projects(list)[0]!.workspaces[0]!.cards[0]!.showWhere).toBe(false)
  })

  it('the open conversation is not done', () => {
    const done = s(1, MAIN, { state: 'running', attention: 'done' })
    expect(statusGroups([done], S, ALL, ulid(1)).map((g) => g.key)).toEqual(['st:idle'])
    expect(statusGroups([done], S, ALL, ulid(9)).map((g) => g.key)).toEqual(['st:done'])
  })
})

describe('order and keys', () => {
  const list = [
    s(7, MAIN, { state: 'waiting' }),
    s(6, NOTES, { state: 'waiting', pinnedAt: at(1) }),
    s(5, WT1, { turnRunning: true }),
    s(4, OTHER, { state: 'waiting' }),
    s(3, MAIN),
    s(2, NOTES, { attention: 'done' }),
    s(1, OTHER, { state: 'ended' }),
  ]

  it('order and keys ignore the search', () => {
    const tree = buildTree(list, null, P, ALL)
    expect(tree.order).toEqual([ulid(6), ulid(7), ulid(3), ulid(5), ulid(4), ulid(1), ulid(2)])
    expect(tree.keysOf).toEqual({
      [ulid(6)]: ['pinned'],
      [ulid(7)]: ['pj:R1', 'ws:/r/app'],
      [ulid(3)]: ['pj:R1', 'ws:/r/app'],
      [ulid(5)]: ['pj:R1', 'ws:/w/app-feat-x'],
      [ulid(4)]: ['pj:R2'],
      [ulid(1)]: ['pj:R2'],
      [ulid(2)]: ['pj:/home/me/notes'],
    })
    for (const filter of [{ query: 'tool' }, { query: 'notes' }]) {
      const filtered = buildTree(list, null, P, filter)
      expect(filtered.order).toEqual(tree.order)
      expect(filtered.keysOf).toEqual(tree.keysOf)
    }
    expect(buildTree(list, null, { ...P, collapsed: ['pj:R1'] }, ALL).order).toEqual(tree.order)

    const byStatus = buildTree(list, null, S, { query: '' })
    expect(byStatus.order).toEqual([ulid(6), ulid(7), ulid(4), ulid(2), ulid(5), ulid(3), ulid(1)])
    expect(byStatus.keysOf[ulid(6)]).toEqual(['pinned'])
    expect(byStatus.keysOf[ulid(4)]).toEqual(['st:waiting'])
    expect(byStatus.keysOf[ulid(1)]).toEqual(['st:ended'])
  })
})

describe('machines (PRD-33)', () => {
  const machinePrefs = (collapsed: string[] = []): Prefs => ({ ...P, collapsed })

  it('each machine has its own tree, pinned section and keys (V3)', () => {
    const lists: Record<string, Session[]> = {
      local: [s(4, MAIN, { pinnedAt: at(1) }), s(3, MAIN), s(2, OTHER)],
      a: [s(14, MAIN), s(13, OTHER, { pinnedAt: at(2) }), s(12, NOTES)],
    }
    const machines = buildMachines(
      ['local', 'a', 'b'],
      (m) => lists[m] ?? null,
      null,
      machinePrefs(['pinned', 'm:a:pj:R2']),
      ALL,
      [],
    )
    expect(machines.map((x) => [x.machine, x.count])).toEqual([
      ['local', 3],
      ['a', 3],
      ['b', 0],
    ])
    const [local, a, b] = machines.map((x) => x.tree)
    expect(local!.pinned).toMatchObject({ key: 'pinned', collapsed: true })
    expect(ids(local!.pinned!.cards)).toEqual([ulid(4)])
    expect((local!.groups as Project[]).map((g) => [g.key, g.collapsed])).toEqual([
      ['pj:R1', false],
      ['pj:R2', false],
    ])
    expect(a!.pinned).toMatchObject({ key: 'm:a:pinned', collapsed: false })
    expect(ids(a!.pinned!.cards)).toEqual([ulid(13)])
    expect((a!.groups as Project[]).map((g) => [g.key, g.collapsed])).toEqual([
      ['m:a:pj:R1', false],
      ['m:a:pj:/home/me/notes', false],
    ])
    expect(a!.keysOf[ulid(14)]).toEqual(['m:a:pj:R1'])
    expect(b!.pinned).toBeNull()
    expect(b!.groups).toEqual([])

    const byStatus = buildMachines(['local', 'a'], (m) => lists[m] ?? null, null, S, ALL, [])
    expect(byStatus[1]!.tree.groups.map((g) => g.key)).toEqual(['m:a:st:idle'])
    const lastSent = buildMachines(
      ['a'],
      () => [s(1, MAIN, { lastSentAt: at(9) }), s(2, MAIN)],
      null,
      { ...P, sortBy: 'lastSent' },
      ALL,
      [],
    )
    expect(lastSent[0]!.tree.order).toEqual([ulid(1), ulid(2)])
  })

  it("only the open machine's conversation is open", () => {
    const done = { attention: 'done' as const }
    const lists: Record<string, Session[]> = {
      local: [s(1, MAIN, done)],
      a: [s(1, MAIN, done)],
    }
    const statusIn = (open: { machine: string; id: string } | null) =>
      buildMachines(['local', 'a'], (m) => lists[m]!, open && [open], P, ALL, []).map((x) => x.worst)
    expect(statusIn(null)).toEqual(['done', 'done'])
    expect(statusIn({ machine: 'a', id: ulid(1) })).toEqual(['done', 'idle'])
    expect(statusIn({ machine: 'local', id: ulid(1) })).toEqual(['idle', 'done'])
  })

  it('a machine counts and lights what it shows (V6)', () => {
    const list = [
      s(3, MAIN, { state: 'running' }),
      s(2, OTHER, { state: 'waiting' }),
      s(1, NOTES, { pinnedAt: at(1), state: 'running', attention: 'failed' }),
    ]
    const [a] = buildMachines(['a'], () => list, null, P, ALL, ['a'])
    expect(a).toMatchObject({ machine: 'a', collapsed: true, count: 3, worst: 'waiting' })
    const [idle] = buildMachines(['a'], () => [list[0]!], null, P, ALL, ['b'])
    expect(idle).toMatchObject({ collapsed: false, count: 1, worst: 'idle' })
    const [found] = buildMachines(['a'], () => list, null, P, { query: 'notes' }, [])
    expect(found).toMatchObject({ count: 1, worst: 'failed' })
    const [none] = buildMachines(['a'], () => null, null, P, ALL, [])
    expect(none).toMatchObject({ count: 0, worst: null })
  })

  it('keys still there', () => {
    const lists = [
      { machine: 'local', sessions: [s(1, MAIN)], terminals: [] },
      { machine: 'a', sessions: [s(2, WT1), s(3, MAIN)], terminals: [] },
      { machine: 'b', sessions: null, terminals: null },
    ]
    const collapsed = [
      'pj:R1',
      'pj:R9',
      'm:a:pj:R1',
      'm:a:ws:/w/app-feat-x',
      'm:a:pj:R2',
      'm:a:st:idle',
      'm:b:pj:R5',
      'm:gone:pj:R1',
    ]
    const kept = keysStillThere(collapsed, lists, true)
    expect(collapsed.filter((k) => kept.has(k))).toEqual([
      'pj:R1',
      'm:a:pj:R1',
      'm:a:ws:/w/app-feat-x',
      'm:a:st:idle',
      'm:b:pj:R5',
    ])
    expect(kept.has('pinned') && kept.has('m:a:pinned') && kept.has('st:waiting')).toBe(true)
    const early = keysStillThere(collapsed, lists.slice(0, 1), false)
    expect(collapsed.filter((k) => early.has(k))).toEqual([
      'pj:R1',
      'm:a:pj:R1',
      'm:a:ws:/w/app-feat-x',
      'm:a:pj:R2',
      'm:a:st:idle',
      'm:b:pj:R5',
      'm:gone:pj:R1',
    ])
  })
})

describe('terminals', () => {
  const t = (n: number, folder: SessionFolder, over: Partial<Terminal> = {}): Terminal =>
    aTerminal(ulid(n), { cwd: folder.key, folder, ...over })
  const tree = (sessions: Session[], terminals: Terminal[], prefs = P, filter = ALL): Tree =>
    buildTree(sessions, null, prefs, filter, 'local', new Map(), terminals)
  const terminalIds = (cards: TerminalCard[]) => cards.map((c) => c.terminal.id)
  const both = (x: { cards: { session: Session }[]; terminals: TerminalCard[] }) => [
    ids(x.cards),
    terminalIds(x.terminals),
  ]
  const keys = (x: Tree) => (x.groups as Project[]).map((p) => p.key)
  const LAST: Prefs = { ...P, sortBy: 'lastSent' }

  it('go under the conversations of their own folder', () => {
    const [app, notes, tool] = tree(
      [s(9, MAIN), s(8, WT1), s(7, OTHER)],
      [t(10, MAIN), t(6, WT2), t(8, NOTES)],
    ).groups as Project[]
    expect(app!.workspaces.map((w) => [w.key, ...both(w)])).toEqual([
      ['ws:/r/app', [ulid(9)], [ulid(10)]],
      ['ws:/w/app-feat-x', [ulid(8)], []],
      ['ws:/w/app-fix-y', [], [ulid(6)]],
    ])
    expect(both(notes!.single!)).toEqual([[], [ulid(8)]])
    expect(notes).toMatchObject({ title: 'notes', tip: '/home/me/notes' })
    expect(notes!.single!.newIn).toBe('/home/me/notes')
    expect(both(tool!.single!)).toEqual([[ulid(7)], []])
  })

  it('are sorted among themselves, by when they were added or last typed in', () => {
    const sessions = [s(3, MAIN, { lastSentAt: at(3) }), s(2, MAIN, { lastSentAt: at(50) })]
    const terminals = [t(6, MAIN), t(5, MAIN, { lastTypedAt: at(90) }), t(4, MAIN)]
    const inMain = (prefs: Prefs, list = terminals) =>
      both((tree(sessions, list, prefs).groups as Project[])[0]!.single!)
    expect(inMain(P)).toEqual([[ulid(3), ulid(2)], [ulid(6), ulid(5), ulid(4)]])
    expect(inMain(LAST)).toEqual([[ulid(2), ulid(3)], [ulid(5), ulid(6), ulid(4)]])
    const typed = terminals.map((x) => (x.id === ulid(4) ? { ...x, lastTypedAt: at(99) } : x))
    expect(inMain(LAST, typed)).toEqual([[ulid(2), ulid(3)], [ulid(4), ulid(5), ulid(6)]])
  })

  it('do not move a project that has conversations', () => {
    const sessions = [s(3, MAIN), s(2, OTHER)]
    for (const prefs of [P, LAST]) {
      expect(keys(tree(sessions, [], prefs))).toEqual(['pj:R1', 'pj:R2'])
      const typed = t(9, OTHER, { busy: true, lastTypedAt: at(99) })
      expect(keys(tree(sessions, [typed], prefs))).toEqual(['pj:R1', 'pj:R2'])
    }
  })

  it('place a project that has only terminals', () => {
    const sessions = [s(5, MAIN), s(3, OTHER)]
    expect(keys(tree(sessions, [t(4, NOTES)]))).toEqual(['pj:R1', 'pj:/home/me/notes', 'pj:R2'])
    const typed = t(4, NOTES, { lastTypedAt: at(9) })
    expect(keys(tree(sessions, [typed], LAST))[0]).toBe('pj:/home/me/notes')
  })

  it('are pinned below the pinned conversations, the newest pin first', () => {
    const { pinned, groups } = tree(
      [s(2, MAIN, { pinnedAt: at(1) }), s(1, MAIN, { pinnedAt: at(2) })],
      [t(4, MAIN, { pinnedAt: at(8) }), t(3, NOTES, { pinnedAt: at(9) })],
    )
    expect(both(pinned!)).toEqual([[ulid(1), ulid(2)], [ulid(3), ulid(4)]])
    expect(pinned!.terminals.map((c) => [c.showWhere, c.where])).toEqual([
      [true, 'notes'],
      [true, 'app · main'],
    ])
    expect(groups).toEqual([])
  })

  it('are one group at the bottom of each machine by status', () => {
    const sessions = [s(2, MAIN, { turnRunning: true })]
    const terminals = [t(4, WT1, { busy: true }), t(3, MAIN, { state: 'ended' }), t(5, NOTES)]
    const lists: Record<string, Terminal[]> = { local: terminals, a: terminals, b: [] }
    const machines = buildMachines(['local', 'a', 'b'], () => sessions, null, S, ALL, [], (m) => lists[m]!)
    for (const { tree } of machines) expect(tree.groups.map((g) => g.key.slice(-7))).toEqual(['working'])
    const groups = machines.map((x) => x.tree.terminalGroup)
    expect(groups.map((g) => g?.key)).toEqual(['terminals', 'm:a:terminals', undefined])
    expect(groups[0]!.count).toBe(3)
    expect(groups[0]!.terminals.map((c) => [c.terminal.id, c.status, c.where, c.showWhere])).toEqual([
      [ulid(5), 'idle', 'notes', true],
      [ulid(4), 'working', 'app · feat-x', true],
      [ulid(3), 'ended', 'app · main', true],
    ])
    expect(tree(sessions, terminals).terminalGroup).toBeNull()
  })

  it('count, but give no light', () => {
    const busy = { busy: true }
    const sessions = [s(3, MAIN), s(2, MAIN, { pinnedAt: at(1) })]
    const terminals = [
      t(9, MAIN, busy),
      t(8, WT1, busy),
      t(7, OTHER, { ...busy, pinnedAt: at(1) }),
      t(1, NOTES, busy),
    ]
    const { pinned, groups } = tree(sessions, terminals)
    const [app, notes] = groups as Project[]
    expect(pinned).toMatchObject({ count: 2, worst: 'idle' })
    expect(app).toMatchObject({ count: 3, worst: 'idle' })
    expect(app!.workspaces.map((w) => [w.count, w.worst])).toEqual([
      [1, null],
      [2, 'idle'],
    ])
    expect(notes).toMatchObject({ count: 1, worst: null })
    const machine = (list: Session[]) =>
      buildMachines(['a'], () => list, null, P, ALL, ['a'], () => terminals)[0]!
    expect(machine(sessions)).toMatchObject({ count: 6, worst: 'idle' })
    expect(machine([])).toMatchObject({ count: 4, worst: null })
  })

  it('are found by name, folder and branch', () => {
    const terminals = [t(4, MAIN, { name: 'Dev server' }), t(3, WT1), t(2, NOTES)]
    const search = (query: string) =>
      (tree([s(1, MAIN)], terminals, P, { query }).groups as Project[]).map((p) => both(p.single!))
    expect(search('dev SERVER')).toEqual([[[], [ulid(4)]]])
    expect(search('feat-x')).toEqual([[[], [ulid(3)]]])
    expect(search('/home/me')).toEqual([[[], [ulid(2)]]])
    expect(search('nothing')).toEqual([])
  })

  it('keep what was folded, and are found where they are', () => {
    const folded = ['pj:/home/me/notes', 'terminals', 'pj:gone']
    const kept = (terminals: Terminal[] | null) => {
      const there = keysStillThere(folded, [{ machine: 'local', sessions: [], terminals }], true)
      return folded.filter((k) => there.has(k))
    }
    expect(kept([t(1, NOTES)])).toEqual(['pj:/home/me/notes', 'terminals'])
    expect(kept(null)).toEqual(folded)
    expect(kept([])).toEqual(['terminals'])

    const machines = (prefs: Prefs) =>
      buildMachines(['local', 'a'], () => [s(1, MAIN)], null, prefs, ALL, [], () => [t(1, NOTES)])
    const at = { machine: 'a', id: ulid(1) }
    const groupsOf = (kind: 'session' | 'terminal', prefs = P) =>
      placeOf(machines(prefs), { ...at, kind })!.groups
    expect(groupsOf('terminal')).toEqual(['m:a:pj:/home/me/notes'])
    expect(groupsOf('terminal', S)).toEqual(['m:a:terminals'])
    expect(groupsOf('session')).toEqual(['m:a:pj:R1'])
  })
})

describe('schedules', () => {
  const inFolder = (id: string, cwd: string, over: Partial<Schedule> = {}) =>
    aSchedule(id, { cwd, ...over })
  const ofSession = (id: string, session: string, over: Partial<Schedule> = {}) =>
    aSchedule(id, { session, ...over })
  const terminal = (n: number, folder: SessionFolder) =>
    aTerminal(ulid(n), { cwd: folder.key, folder })

  interface Given {
    lists?: Record<string, Session[] | null>
    terminals?: Terminal[]
    prefs?: Prefs
    filter?: Filter
    machinesKnown?: boolean
  }
  const build = (schedules: Schedule[], given: Given = {}) => {
    const { lists = { local: [] }, terminals = [], prefs = P, filter = ALL } = given
    return buildMachines(
      Object.keys(lists),
      (m) => lists[m] ?? null,
      null,
      prefs,
      filter,
      [],
      (m) => (m === 'local' ? terminals : []),
      schedules,
      given.machinesKnown,
    )
  }
  const treeOf = (schedules: Schedule[], given: Given = {}) => build(schedules, given)[0]!.tree
  const projectsIn = (tree: Tree) => tree.groups as Project[]
  const idsIn = (group: { schedules: Schedule[] } | null) => group?.schedules.map((x) => x.id)

  it('are folded in the folder they work in', () => {
    const schedules = [inFolder('B', NOTES.key), inFolder('A', NOTES.key)]
    const [notes, tool] = projectsIn(
      treeOf(schedules, { lists: { local: [s(2, NOTES), s(1, OTHER)] } }),
    )
    expect(notes!.single!.schedules).toMatchObject({ key: 'sc:/home/me/notes', collapsed: true })
    expect(idsIn(notes!.single!.schedules)).toEqual(['A', 'B'])
    expect(notes).toMatchObject({ count: 1, worst: 'idle' })
    expect(tool!.single!.schedules).toBeNull()
  })

  it('go to the workspace of their repo', () => {
    const [app, ...rest] = projectsIn(
      treeOf([inFolder('A', WT1.key)], { lists: { local: [s(2, MAIN), s(1, WT1)] } }),
    )
    expect(rest).toEqual([])
    expect(app!.workspaces.map((w) => [w.label, idsIn(w.schedules)])).toEqual([
      ['main', undefined],
      ['feat-x', ['A']],
    ])
  })

  it('find a folder that has only terminals', () => {
    const [notes, ...rest] = projectsIn(
      treeOf([inFolder('A', NOTES.key)], { terminals: [terminal(1, NOTES)] }),
    )
    expect(rest).toEqual([])
    expect(idsIn(notes!.single!.schedules)).toEqual(['A'])
  })

  it('make a group of a folder that has nothing else, below the others and by name', () => {
    const schedules = [
      inFolder('A', 'F:\\work\\zoo'),
      inFolder('B', 'F:\\work\\ant'),
      inFolder('C', 'F:\\home\\zoo'),
    ]
    const groups = projectsIn(treeOf(schedules, { lists: { local: [s(1, OTHER)] } }))
    expect(groups.map((p) => [p.title, p.hint])).toEqual([
      ['tool · master', null],
      ['ant', null],
      ['zoo', 'home'],
      ['zoo', 'work'],
    ])
    expect(groups[1]).toMatchObject({ collapsed: false, count: 0, worst: null, tip: 'F:\\work\\ant' })
    expect(groups[1]!.single).toMatchObject({ cards: [], terminals: [], newIn: 'F:\\work\\ant' })
    expect(idsIn(groups[1]!.single!.schedules)).toEqual(['B'])
  })

  it('do not go to the folder of a lead whose worker is in theirs', () => {
    const lead = s(3, MAIN)
    const worker = s(2, NOTES, {
      lead: { session: ulid(3), hub: 'H', title: '', machine: '' },
    })
    const groups = projectsIn(
      treeOf([inFolder('A', NOTES.key)], { lists: { local: [lead, worker] } }),
    )
    expect(groups.map((p) => [p.name, idsIn(p.single!.schedules)])).toEqual([
      ['app', undefined],
      ['notes', ['A']],
    ])
  })

  it('are one group at the bottom by status, without those of a conversation', () => {
    const tree = treeOf([inFolder('A', NOTES.key), ofSession('B', ulid(1))], {
      lists: { local: [s(1, NOTES)] },
      terminals: [terminal(2, NOTES)],
      prefs: S,
    })
    expect(tree.terminalGroup?.count).toBe(1)
    expect(tree.scheduleGroup).toMatchObject({ key: 'sc:', collapsed: true })
    expect(idsIn(tree.scheduleGroup)).toEqual(['A'])
  })

  it.each([
    ['project', P],
    ['status', S],
  ])('stay in sight when what they work on is gone, by %s', (_, prefs) => {
    const lists = { local: [s(1, NOTES)], a: [s(2, NOTES)] }
    const schedules = [
      ofSession('A', ulid(9), { machine: 'a' }),
      ofSession('B', ulid(1), { machine: 'gone' }),
      inFolder('C', NOTES.key, { machine: 'gone' }),
      ofSession('D', ulid(1)),
    ]
    const [local, a] = build(schedules, { lists, prefs }).map((x) => x.tree.scheduleGroup)
    expect(idsIn(local!)).toEqual(['B', 'C'])
    expect(a).toMatchObject({ key: 'm:a:sc:' })
    expect(idsIn(a!)).toEqual(['A'])
  })

  it('have no group at the bottom by project while all have their place', () => {
    const schedules = [inFolder('A', NOTES.key), ofSession('B', ulid(1))]
    expect(treeOf(schedules, { lists: { local: [s(1, NOTES)] } }).scheduleGroup).toBeNull()
  })

  it('are not taken for lost before the lists are read', () => {
    const schedules = [
      ofSession('A', ulid(9), { machine: 'a' }),
      inFolder('B', NOTES.key, { machine: 'b' }),
    ]
    const early = build(schedules, { lists: { local: [], a: null }, machinesKnown: false })
    for (const { tree } of early) expect(tree.keysOfSchedules).toEqual({})
    const known = build(schedules, { lists: { local: [], a: [] } })
    expect(known.map((x) => idsIn(x.tree.scheduleGroup))).toEqual([['B'], ['A']])
  })

  it('are not shown in a search', () => {
    const given = { lists: { local: [s(1, NOTES)] }, filter: { query: 'notes' } }
    const schedules = [inFolder('A', NOTES.key), inFolder('B', '/x/notes'), ofSession('C', 'gone')]
    const tree = treeOf(schedules, given)
    expect(projectsIn(tree).map((p) => p.single!.schedules)).toEqual([null])
    expect(tree.scheduleGroup).toBeNull()
  })

  it('are found where they are', () => {
    const schedules = [inFolder('A', WT1.key), inFolder('B', '/x/y'), ofSession('C', 'gone')]
    const lists = { local: [s(2, MAIN), s(1, WT1)] }
    const groupsOf = (id: string, prefs = P) =>
      placeOfSchedule(build(schedules, { lists, prefs }), id)?.groups
    expect(groupsOf('A')).toEqual(['pj:R1', 'ws:/w/app-feat-x', 'sc:/w/app-feat-x'])
    expect(groupsOf('B')).toEqual(['sp:/x/y', 'sc:/x/y'])
    expect(groupsOf('C')).toEqual(['sc:'])
    expect(groupsOf('A', S)).toEqual(['sc:'])
    expect(groupsOf('D')).toBeUndefined()
  })

  it('are unfolded when that was remembered', () => {
    const prefs = { ...P, expanded: ['sc:/home/me/notes'] }
    const [notes] = projectsIn(treeOf([inFolder('A', NOTES.key)], { prefs }))
    expect(notes!.single!.schedules!.collapsed).toBe(false)
  })

  it('keep what was unfolded until they are gone', () => {
    const keys = ['sc:/x/y', 'sp:/x/y', 'sc:', 'm:a:sc:', 'm:b:sc:/x/y']
    const lists = [
      { machine: 'local', sessions: [], terminals: [] },
      { machine: 'a', sessions: [], terminals: [] },
    ]
    const kept = (schedules: Schedule[] | null, machinesKnown = true) => {
      const there = keysStillThere(keys, lists, machinesKnown, schedules)
      return keys.filter((k) => there.has(k))
    }
    expect(kept(null)).toEqual(keys)
    expect(kept([inFolder('A', '/x/y')])).toEqual(['sc:/x/y', 'sp:/x/y', 'sc:'])
    expect(kept([ofSession('A', 'gone', { machine: 'a' })])).toEqual(['m:a:sc:'])
    expect(kept([], false)).toEqual(keys)
    expect(kept([])).toEqual([])
  })
})
