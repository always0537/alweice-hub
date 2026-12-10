import { describe, expect, it } from 'vitest'
import type { Session, SessionFolder } from '../src/api'
import {
  buildTree,
  type Filter,
  type Prefs,
  type Project,
  type StatusGroup,
} from '../src/components/sidebar/model'
import { sessionOf } from './harness'

const CROCKFORD = '0123456789ABCDEFGHJKMNPQRSTVWXYZ'
const BASE_MS = 1_765_000_000_000

/** A ULID made at `BASE_MS + n` seconds: a larger `n` is a session added later. */
function ulid(n: number): string {
  let ms = BASE_MS + n * 1000
  let time = ''
  for (let i = 0; i < 10; i++) {
    time = CROCKFORD[ms % 32]! + time
    ms = Math.floor(ms / 32)
  }
  return time + String(n).padStart(16, '0')
}

/** Seconds since the epoch at `BASE_MS + n` seconds, as `lastSentAt` and `pinnedAt` are. */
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

/** A session `n` (see `ulid`) in `folder`. */
const s = (n: number, folder: SessionFolder, over: Partial<Session> = {}): Session =>
  sessionOf(ulid(n), { cwd: folder.key, folder, state: 'running', ...over })

const P: Prefs = { groupBy: 'project', sortBy: 'added', collapsed: [] }
const S: Prefs = { groupBy: 'status', sortBy: 'added', collapsed: [] }
const ALL: Filter = { status: 'all', query: '' }

const projects = (sessions: Session[], prefs = P, filter = ALL, open: string | null = null) =>
  buildTree(sessions, open, prefs, filter).groups as Project[]
const statusGroups = (sessions: Session[], prefs = S, filter = ALL, open: string | null = null) =>
  buildTree(sessions, open, prefs, filter).groups as StatusGroup[]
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

    const found = projects(list, P, { status: 'all', query: 'beta' })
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
    // Order in the input does not matter either.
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
    // tool (50) › app: feat-x (20) then main (10 › 5 by id time) › notes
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

    // The same time: newest id first. No time at all: the id's.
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
        // The pinned card sent at 99 lifts neither app above tool nor its feat-x within app.
        expect((tree.groups as Project[]).map((p) => p.key)).toEqual(['pj:R2', 'pj:R1'])
        expect((tree.groups as Project[])[1]!.workspaces.map((w) => w.key)).toEqual([
          'ws:/w/app-feat-x',
          'ws:/r/app',
        ])
      }
    }
    // Pinned in the same second: the newer id first.
    const twins = [s(1, MAIN, { pinnedAt: at(1) }), s(2, MAIN, { pinnedAt: at(1) })]
    const same = buildTree(twins, null, P, ALL)
    expect(ids(same.pinned!.cards)).toEqual([ulid(2), ulid(1)])
    expect(buildTree([s(1, MAIN)], null, P, ALL).pinned).toBeNull()
  })

  it('filters and search apply before grouping', () => {
    const list = [
      s(6, MAIN, { state: 'waiting', pinnedAt: at(1) }),
      s(5, MAIN, { state: 'waiting' }),
      s(4, WT1, { turnRunning: true }),
      s(3, OTHER, { state: 'waiting' }),
      s(2, NOTES),
      s(1, WT1, { pinnedAt: at(2) }),
    ]
    const waiting = buildTree(list, null, P, { status: 'waiting', query: '' })
    expect(ids(waiting.pinned!.cards)).toEqual([ulid(6)])
    const wp = waiting.groups as Project[]
    expect(wp.map((p) => p.key)).toEqual(['pj:R1', 'pj:R2'])
    // Only the main checkout is left in app: no workspace layer.
    expect(wp[0]!.single!.key).toBe('ws:/r/app')
    expect(ids(wp[0]!.single!.cards)).toEqual([ulid(5)])

    const working = buildTree(list, null, P, { status: 'working', query: '' })
    expect(working.pinned).toBeNull()
    expect((working.groups as Project[]).map((p) => p.single!.key)).toEqual(['ws:/w/app-feat-x'])

    const byBranch = buildTree(list, null, P, { status: 'all', query: '  FEAT-X ' })
    expect(ids(byBranch.pinned!.cards)).toEqual([ulid(1)])
    expect((byBranch.groups as Project[]).map((p) => ids(p.single!.cards))).toEqual([[ulid(4)]])
    // The branch alone, not in the path.
    const elsewhere = s(9, repoFolder('/w/wt3', 'R1', 'app', 'worktree', 'feat-z'))
    const onlyBranch = buildTree([elsewhere, ...list], null, P, { status: 'all', query: 'FEAT-Z' })
    expect((onlyBranch.groups as Project[]).map((p) => ids(p.single!.cards))).toEqual([[ulid(9)]])

    const q = (query: string) =>
      buildTree(list, null, S, { status: 'all', query }).groups.flatMap((g) =>
        ids((g as StatusGroup).cards),
      )
    expect(q(`title ${ulid(3)}`.toUpperCase())).toEqual([ulid(3)])
    expect(q('/HOME/ME')).toEqual([ulid(2)])
    expect(q('work')).toHaveLength(4)
    expect(q('nothing like it')).toEqual([])
    expect(buildTree(list, null, S, { status: 'all', query: 'nothing' }).pinned).toBeNull()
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

    const filtered = buildTree(list, null, { ...P, collapsed }, { status: 'all', query: 'feat-x' })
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

    // Sorted within the group by `sortBy`; another card changing group moves no one else.
    const ended = [s(9, MAIN, { state: 'ended' }), s(8, WT1, { state: 'ended' }), ...list]
    const L: Prefs = { ...S, sortBy: 'lastSent' }
    const withSend = ended.map((x) => (x.id === ulid(3) ? { ...x, lastSentAt: at(500) } : x))
    const endedIds = (list: Session[]) => ids(statusGroups(list, L).at(-1)!.cards)
    expect(endedIds(withSend)).toEqual([ulid(3), ulid(9), ulid(8), ulid(7)])
    const moved = withSend.map((x) => (x.id === ulid(8) ? { ...x, state: 'waiting' as const } : x))
    expect(endedIds(moved)).toEqual([ulid(3), ulid(9), ulid(7)])
    // Project mode cards show no second line.
    expect(projects(list)[0]!.workspaces[0]!.cards[0]!.showWhere).toBe(false)
  })

  it('the open conversation is not done', () => {
    const done = s(1, MAIN, { state: 'running', attention: 'done' })
    expect(statusGroups([done], S, ALL, ulid(1)).map((g) => g.key)).toEqual(['st:idle'])
    expect(statusGroups([done], S, ALL, ulid(9)).map((g) => g.key)).toEqual(['st:done'])
    expect(buildTree([done], ulid(1), P, ALL).counts.idle).toBe(1)
  })
})

describe('order, keys and counts', () => {
  const list = [
    s(7, MAIN, { state: 'waiting' }),
    s(6, NOTES, { state: 'waiting', pinnedAt: at(1) }),
    s(5, WT1, { turnRunning: true }),
    s(4, OTHER, { state: 'waiting' }),
    s(3, MAIN),
    s(2, NOTES, { attention: 'done' }),
    s(1, OTHER, { state: 'ended' }),
  ]

  it('order and keys ignore filters', () => {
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
    for (const filter of [
      { status: 'waiting', query: '' },
      { status: 'working', query: 'tool' },
    ] as Filter[]) {
      const filtered = buildTree(list, null, P, filter)
      expect(filtered.order).toEqual(tree.order)
      expect(filtered.keysOf).toEqual(tree.keysOf)
    }
    // Collapsed groups are in the order all the same.
    expect(buildTree(list, null, { ...P, collapsed: ['pj:R1'] }, ALL).order).toEqual(tree.order)

    const byStatus = buildTree(list, null, S, { status: 'working', query: '' })
    expect(byStatus.order).toEqual([ulid(6), ulid(7), ulid(4), ulid(2), ulid(5), ulid(3), ulid(1)])
    expect(byStatus.keysOf[ulid(6)]).toEqual(['pinned'])
    expect(byStatus.keysOf[ulid(4)]).toEqual(['st:waiting'])
    expect(byStatus.keysOf[ulid(1)]).toEqual(['st:ended'])
  })

  it('counts and waiting ignore filters', () => {
    const four = [
      s(4, MAIN, { state: 'waiting' }),
      s(3, OTHER, { state: 'waiting', pinnedAt: at(1) }),
      s(2, WT1, { turnRunning: true }),
      s(1, NOTES),
    ]
    const expected = { waiting: 2, failed: 0, done: 0, working: 1, idle: 1, ended: 0 }
    for (const filter of [
      ALL,
      { status: 'working', query: '' },
      { status: 'all', query: 'notes' },
    ] as Filter[]) {
      const tree = buildTree(four, null, P, filter)
      expect(tree.counts).toEqual(expected)
      expect(tree.waiting).toEqual([ulid(3), ulid(4)])
    }

    const tree = buildTree(list, null, P, ALL)
    expect(tree.waiting).toEqual([ulid(6), ulid(7), ulid(4)])
    expect(tree.counts.done).toBe(1)
    const opened = buildTree(list, ulid(2), P, ALL)
    expect(opened.counts).toMatchObject({ done: 0, idle: 2 })
  })
})
