// Pasting what was cut or copied on another machine (PRD-39 S7): when the menu offers Paste and
// what it says when an older Hub keeps it from doing so, planning the transfer, in batches when it
// is long, the questions asked before it starts, a machine that cannot take part, a plan gone, and
// the wait while it is planned (V3–V13).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { ApiError, type MachineView, type Session } from '../src/api'
import { clipboard, setClipboard } from '../src/files/clipboard'
import { resetConflicts } from '../src/files/conflicts'
import { hideNotice } from '../src/files/notice'
import { closeNoTrash } from '../src/files/transferAsk'
import { resetTree } from '../src/files/tree'
import { clearSelection } from '../src/files/treeActions'
import { planAndStart, type Transfer, transfers } from '../src/files/transfers'
import { closeRightPanel, resetRightPanel } from '../src/workspace/layout'
import { answer, calls, error, later, sessionOf, settle, useFakeCore, wrapper } from './harness'
import {
  byTest,
  dir,
  file,
  hello,
  LIST,
  m1,
  menuItems,
  menuNotes,
  openMenu,
  openPanel,
  page,
  pick,
  S1,
  sent,
  signedIn,
} from './tree-helpers'

useFakeCore()

beforeEach(() => {
  resetRightPanel()
  resetTree()
  clearSelection()
  setClipboard(null)
})
afterEach(() => {
  vi.useRealTimers()
  resetConflicts()
  closeNoTrash()
  closeRightPanel()
  setClipboard(null)
  hideNotice()
})

const PLAN = 'POST /api/transfers/plan'
const START = 'POST /api/transfers'

const box = (id: string, over: Partial<MachineView> = {}): MachineView => ({
  ...m1,
  id,
  name: `box-${id.slice(1)}`,
  target: `wc@${id}`,
  features: ['files', 'files-manage', 'files-transfer'],
  ...over,
})

const transfer = (id: string, over: Partial<Transfer> = {}): Transfer => ({
  id,
  op: 'copy',
  from: 'm1',
  to: 'm2',
  dest: '/in',
  name: 'a',
  count: 1,
  state: 'queued',
  wait: null,
  files: 1,
  doneFiles: 0,
  bytes: 1,
  doneBytes: 0,
  speed: null,
  eta: null,
  failed: 0,
  at: 1,
  ended: null,
  ...over,
})

const planned = (over: Record<string, unknown> = {}) => ({
  status: 200,
  body: { plan: 'P1', files: 1, bytes: 1, conflicts: [], noTrash: [], renamed: [], ...over },
})
const started = (id = 'P1') => ({ status: 200, body: { transfer: transfer(id) } })

/** Conversation S8 on m2, in `/in`: the panel on m2 shows its folder. */
const S8 = sessionOf('S8', { cwd: '/in' })

/**
 * Machines m1 (`box-1`) and m2 (`box-2`) as `m1` and `m2` say, m1 holding `onM1`; the panel at
 * `/w/p` on this machine (folders `docs`, `hub` that takes nothing, file `a.txt`), or at `/in` on
 * m2 (folder `d`) with `panelOn: 'm2'`.
 */
async function machines(
  opts: {
    m1?: Partial<MachineView>
    m2?: Partial<MachineView>
    onM1?: Session[]
    panelOn?: 'local' | 'm2'
  } = {},
) {
  signedIn([S1], [box('m1', opts.m1), box('m2', opts.m2)])
  for (const [id, list] of [
    ['m1', opts.onM1 ?? []],
    ['m2', [S8]],
  ] as const) {
    answer(`GET /api/machines/${id}/api/sessions`, {
      status: 200,
      body: { sessions: list, seq: 0, run: `R${id}` },
    })
    answer(`GET /api/machines/${id}/api/agents`, { status: 200, body: { agents: [] } })
    for (const s of list) answer(`GET /api/machines/${id}/api/sessions/${s.id}/items`, 'pending')
  }
  answer('POST /api/machines/m2/api/files/watch', {
    status: 200,
    body: { lease: 'L2', watching: ['/in'], fallback: [] },
  })
  answer('POST /api/machines/m2/api/files/stat', {
    status: 200,
    body: { items: [{ path: '/in', kind: 'dir', mtime: 1 }] },
  })
  answer(LIST('/in', 0, 'm2'), page('/in', [dir('d')]))
  answer(
    LIST('/w/p'),
    page('/w/p', [dir('docs'), dir('hub', { lock: 'hub', inside: true }), file('a.txt')], {
      parent: '/w',
    }),
  )
  await openPanel(opts.panelOn === 'm2' ? '/m/m2/sessions/S8' : '/sessions/S1')
  await hello({ m1: 'Rm1', m2: 'Rm2' })
}

const dialog = () => document.querySelector('dialog[open]')
const title = () => dialog()?.querySelector('h2')?.textContent?.trim() ?? null
const buttons = () =>
  [...(dialog()?.querySelectorAll('footer button') ?? [])].map((b) => b.textContent?.trim())
async function press(text: string) {
  const b = [...(dialog()?.querySelectorAll('button') ?? [])].find(
    (x) => (x.textContent?.trim() || x.getAttribute('aria-label')) === text,
  )
  if (!b) throw new Error(`no button "${text}"`)
  b.click()
  await settle()
}
const toast = () => wrapper.find('[data-test=toast]')
// The list read the panel's Transfers button counts from is not one.
const transferCalls = () =>
  calls.filter(
    (c) => c.path.startsWith('/api/transfers') && `${c.method} ${c.path}` !== 'GET /api/transfers',
  )

describe('planning and starting (V5)', () => {
  it('plans once, starts with no answers, and the transfer comes first in the list', async () => {
    await machines()
    answer(PLAN, planned())
    answer(START, started())
    expect(await planAndStart('copy', 'm1', ['/a', '/a/b'], 'm2', '/in')).toBe(true)
    expect(sent(PLAN)).toEqual([
      { op: 'copy', from: 'm1', to: 'm2', dest: '/in', paths: ['/a'], final: true },
    ])
    expect(sent(START)).toEqual([{ plan: 'P1', answers: {} }])
    expect(transfers().value[0]?.id).toBe('P1')
  })
})

describe('too many (V6)', () => {
  it('asks the core nothing', async () => {
    await machines()
    const many = Array.from({ length: 1001 }, (_, i) => `/r/f${i}`)
    const tried = planAndStart('copy', 'm1', many, 'm2', '/in')
    await expect(tried).rejects.toBeInstanceOf(ApiError)
    await expect(tried).rejects.toMatchObject({
      code: 'TOO_MANY',
      message: 'Select at most 1000 items to paste.',
    })
    expect(transferCalls()).toEqual([])
  })
})

describe('in batches (V7)', () => {
  it('sends the paths of a long plan in bodies the core takes, the last one final', async () => {
    await machines()
    const paths = Array.from({ length: 900 }, (_, i) => `/data/${'x'.repeat(140)}${i}`)
    const more = { status: 200, body: { plan: 'P1' } }
    answer(PLAN, more, more, planned())
    answer(START, started())
    expect(await planAndStart('copy', 'm1', paths, 'm2', '/in')).toBe(true)
    const bodies = calls.filter((c) => `${c.method} ${c.path}` === PLAN).map((c) => c.body!)
    expect(bodies.length).toBeGreaterThanOrEqual(3)
    for (const b of bodies) expect(new TextEncoder().encode(b).length).toBeLessThanOrEqual(49152)
    const batches = bodies.map((b) => JSON.parse(b) as Record<string, unknown>)
    const [first, ...rest] = batches
    const last = rest.at(-1)!
    expect(first).toMatchObject({ op: 'copy', from: 'm1', to: 'm2', dest: '/in', final: false })
    expect(first).not.toHaveProperty('plan')
    for (const b of rest.slice(0, -1)) {
      expect(Object.keys(b).sort()).toEqual(['final', 'paths', 'plan'])
      expect(b).toMatchObject({ plan: 'P1', final: false })
    }
    expect(Object.keys(last).sort()).toEqual(['final', 'paths', 'plan'])
    expect(last).toMatchObject({ plan: 'P1', final: true })
    expect(batches.flatMap((b) => b.paths as string[])).toEqual(paths)
    expect(sent(START)).toEqual([{ plan: 'P1', answers: {} }])
  })
})

describe("a chat's working folder (V8)", () => {
  const working = [sessionOf('S9', { title: 'Train', cwd: '/r/x' })]

  it("asks before a move, naming that machine's chats; Cancel sends nothing", async () => {
    await machines({ onM1: working })
    const tried = planAndStart('move', 'm1', ['/r/x'], 'm2', '/in')
    await settle()
    expect(dialog()?.querySelector('[data-test=work-folders-chat]')?.textContent?.trim()).toBe(
      'Train',
    )
    await press('Cancel')
    expect(await tried).toBe(false)
    expect(transferCalls()).toEqual([])
  })

  it('does not ask before a copy', async () => {
    await machines({ onM1: working })
    answer(PLAN, planned())
    answer(START, started())
    expect(await planAndStart('copy', 'm1', ['/r/x'], 'm2', '/in')).toBe(true)
  })
})

describe('name conflicts (V9)', () => {
  const conflicts = [{ rel: 'a/x.txt', existing: 'file', incoming: 'file' }]

  it('asks each, and starts with the answers', async () => {
    await machines()
    answer(PLAN, planned({ conflicts }))
    answer(START, started())
    const tried = planAndStart('copy', 'm1', ['/a'], 'm2', '/in')
    await settle()
    expect(title()).toBe('x.txt already exists here.')
    await press('Replace')
    expect(await tried).toBe(true)
    expect(sent(START)).toEqual([{ plan: 'P1', answers: { 'a/x.txt': 'replace' } }])
  })

  it('starts nothing when the dialog is closed', async () => {
    await machines()
    answer(PLAN, planned({ conflicts }))
    const tried = planAndStart('copy', 'm1', ['/a'], 'm2', '/in')
    await settle()
    await press('Close')
    expect(await tried).toBe(false)
    expect(sent(START)).toEqual([])
  })
})

describe('no trash (V10)', () => {
  const noTrash = ['/mnt/share/v']

  async function ask(over: Record<string, unknown> = {}) {
    await machines()
    answer(PLAN, planned({ noTrash, ...over }))
    answer(START, started())
    const tried = planAndStart('move', 'm1', ['/mnt/share/v'], 'm2', '/in')
    await settle()
    return { tried }
  }

  it('asks what becomes of the originals', async () => {
    const { tried } = await ask()
    expect(title()).toBe("box-1 can't keep these in the trash.")
    expect(
      [...(dialog()?.querySelectorAll('[data-test=no-trash-item]') ?? [])].map((li) =>
        li.textContent?.trim(),
      ),
    ).toEqual(['v'])
    expect(dialog()?.querySelector('[data-test=no-trash-after]')?.textContent?.trim()).toBe(
      'After copying:',
    )
    expect(buttons()).toEqual(['Delete originals permanently', 'Keep originals'])
    await press('Delete originals permanently')
    expect(await tried).toBe(true)
    expect(sent(START)).toEqual([{ plan: 'P1', answers: {}, noTrash: 'delete' }])
  })

  it('keeps them when asked to', async () => {
    const { tried } = await ask()
    await press('Keep originals')
    expect(await tried).toBe(true)
    expect(sent(START)).toEqual([{ plan: 'P1', answers: {}, noTrash: 'keep' }])
  })

  it('starts nothing when closed', async () => {
    const { tried } = await ask()
    await press('Close')
    expect(await tried).toBe(false)
    expect(sent(START)).toEqual([])
  })

  it('asks after the conflicts', async () => {
    const { tried } = await ask({ conflicts: [{ rel: 'v/y', existing: 'dir', incoming: 'dir' }] })
    expect(title()).toBe('y already exists here.')
    await press('Skip')
    expect(title()).toBe("box-1 can't keep these in the trash.")
    await press('Keep originals')
    expect(await tried).toBe(true)
    expect(sent(START)).toEqual([{ plan: 'P1', answers: { 'v/y': 'skip' }, noTrash: 'keep' }])
  })

  it('is not asked for a copy', async () => {
    await machines()
    answer(PLAN, planned({ noTrash }))
    answer(START, started())
    expect(await planAndStart('copy', 'm1', ['/mnt/share/v'], 'm2', '/in')).toBe(true)
    expect(sent(START)).toEqual([{ plan: 'P1', answers: {} }])
  })
})

describe('a machine that cannot take part now (V11)', () => {
  const refusedWith = async (code: string, id = 'm2') => {
    await machines({ m1: { remoteVersion: '0.9.1' }, m2: { remoteVersion: '0.9.0' } })
    answer(PLAN, error(409, code, `Machine ${id} can't be used now.`))
    const tried = planAndStart('copy', 'm1', ['/a'], 'm2', '/in')
    expect(await tried).toBe(false)
    await settle()
    expect(sent(START)).toEqual([])
    expect(toast().text()).not.toContain(code)
    return toast().text()
  }

  it('says it is offline', async () => {
    expect(await refusedWith('MACHINE_UNAVAILABLE')).toBe('box-2 is offline.')
  })

  it('says it runs an older Hub', async () => {
    expect(await refusedWith('MACHINE_OUTDATED')).toBe(
      'box-2 runs Hub 0.9.0. Update it in Machines to copy files between machines.',
    )
  })

  it('says an incompatible one is offline', async () => {
    expect(await refusedWith('MACHINE_INCOMPATIBLE')).toBe('box-2 is offline.')
  })

  it('names the machine the core named', async () => {
    expect(await refusedWith('MACHINE_OUTDATED', 'm1')).toBe(
      'box-1 runs Hub 0.9.1. Update it in Machines to copy files between machines.',
    )
  })
})

describe('a plan gone (V12)', () => {
  const gone = error(404, 'PLAN_GONE', 'The plan is gone.')

  it('is made and asked again, once', async () => {
    await machines()
    answer(PLAN, planned(), planned({ plan: 'P2' }))
    answer(START, gone, started('P2'))
    expect(await planAndStart('copy', 'm1', ['/a'], 'm2', '/in')).toBe(true)
    expect(sent(PLAN)).toHaveLength(2)
    expect(sent(START)).toEqual([
      { plan: 'P1', answers: {} },
      { plan: 'P2', answers: {} },
    ])
  })

  it('gone twice, the error is thrown', async () => {
    await machines()
    answer(PLAN, planned())
    answer(START, gone)
    await expect(planAndStart('copy', 'm1', ['/a'], 'm2', '/in')).rejects.toMatchObject({
      code: 'PLAN_GONE',
    })
    expect(sent(START)).toHaveLength(2)
  })
})

describe('the wait (V13)', () => {
  it('shows while the plan is made, for as long as it takes', async () => {
    await machines()
    const planning = () => wrapper.find('[data-test=transfer-planning]')
    expect(planning().exists()).toBe(false)
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    const reply = later()
    answer(PLAN, reply.reply)
    answer(START, started())
    const tried = planAndStart('copy', 'm1', ['/a'], 'm2', '/in')
    await vi.advanceTimersByTimeAsync(0)
    expect(planning().exists()).toBe(true)
    expect(planning().attributes('role')).toBe('status')
    await vi.advanceTimersByTimeAsync(30_000)
    const init = vi
      .mocked(fetch)
      .mock.calls.find(([path]) => path === '/api/transfers/plan')?.[1] as RequestInit
    expect(init.signal?.aborted).toBe(false)
    reply.give(planned())
    expect(await tried).toBe(true)
    await vi.advanceTimersByTimeAsync(0)
    expect(planning().exists()).toBe(false)
  })
})

describe('Paste in the menu (V3)', () => {
  it("offers Paste for another machine's items, on a folder of m2 or of this machine", async () => {
    await machines({ panelOn: 'm2' })
    setClipboard({ machine: 'm1', op: 'copy', paths: ['/a'] })
    await openMenu('/in/d')
    expect(menuItems()).toContain('Paste')
  })

  it('on this machine too, but not on a folder that takes nothing', async () => {
    await machines()
    setClipboard({ machine: 'm1', op: 'copy', paths: ['/a'] })
    await openMenu('/w/p/docs')
    expect(menuItems()).toContain('Paste')
    await openMenu('/w/p/hub')
    expect(menuItems()).not.toContain('Paste')
  })

  type Over = { m1?: Partial<MachineView>; m2?: Partial<MachineView> }
  const without: [string, Over][] = [
    ['the source offline', { m1: { state: 'offline', reason: 'unreachable' } }],
    ['the source incompatible', { m1: { compatible: false, remoteApi: 2 } }],
    ['the source without transfers', { m1: { features: ['files', 'files-manage'] } }],
    ['the destination without transfers', { m2: { features: ['files', 'files-manage'] } }],
  ]
  for (const [what, over] of without) {
    it(`not with ${what}`, async () => {
      await machines({ ...over, panelOn: 'm2' })
      setClipboard({ machine: 'm1', op: 'copy', paths: ['/a'] })
      await openMenu('/in/d')
      expect(menuItems()).toContain('Copy')
      expect(menuItems()).not.toContain('Paste')
    })
  }

  it('pastes what this machine cut as before', async () => {
    await machines({ panelOn: 'm2' })
    setClipboard({ machine: 'm2', op: 'copy', paths: ['/in/x'] })
    answer('POST /api/machines/m2/api/files/jobs', {
      status: 200,
      body: {
        job: {
          id: 'J1',
          op: 'copy',
          dest: '/in/d',
          state: 'checking',
          conflicts: [],
          done: 0,
          ok: 0,
          total: 0,
          bytes: 0,
          totalBytes: 0,
          current: null,
          results: [],
          at: 1,
        },
      },
    })
    await openMenu('/in/d')
    await pick('Paste')
    expect(sent('POST /api/machines/m2/api/files/jobs')).toEqual([
      { op: 'copy', sources: ['/in/x'], dest: '/in/d' },
    ])
    expect(transferCalls()).toEqual([])
  })
})

describe('an older Hub (V4)', () => {
  const outdated = { features: ['files', 'files-manage'], remoteVersion: '0.9.0' }

  it('says the destination needs an update, in place of Paste', async () => {
    await machines({ m2: outdated, panelOn: 'm2' })
    setClipboard({ machine: 'm1', op: 'copy', paths: ['/a'] })
    await openMenu('/in/d')
    expect(menuItems()).not.toContain('Paste')
    expect(menuNotes()).toEqual([
      'box-2 runs Hub 0.9.0. Update it in Machines to copy files between machines.',
    ])
  })

  it('says the source needs one when it is the older', async () => {
    await machines({ m1: outdated, panelOn: 'm2' })
    setClipboard({ machine: 'm1', op: 'copy', paths: ['/a'] })
    await openMenu('/in/d')
    expect(menuItems()).not.toContain('Paste')
    expect(menuNotes()).toEqual([
      'box-1 runs Hub 0.9.0. Update it in Machines to copy files between machines.',
    ])
  })

  it('says nothing when the source is offline', async () => {
    await machines({ m1: { ...outdated, state: 'offline', reason: 'unreachable' }, panelOn: 'm2' })
    setClipboard({ machine: 'm1', op: 'copy', paths: ['/a'] })
    await openMenu('/in/d')
    expect(menuItems()).toContain('Copy')
    expect(menuNotes()).toEqual([])
  })
})

describe('pasting from the menu (V5, V6)', () => {
  it('starts the transfer; what was copied stays to paste again', async () => {
    await machines({ panelOn: 'm2' })
    setClipboard({ machine: 'm1', op: 'copy', paths: ['/a', '/a/b'] })
    answer(PLAN, planned())
    answer(START, started())
    await openMenu('/in/d')
    await pick('Paste')
    expect(sent(PLAN)).toEqual([
      { op: 'copy', from: 'm1', to: 'm2', dest: '/in/d', paths: ['/a'], final: true },
    ])
    expect(sent(START)).toEqual([{ plan: 'P1', answers: {} }])
    expect(transfers().value[0]?.id).toBe('P1')
    expect(clipboard.value).toEqual({ machine: 'm1', op: 'copy', paths: ['/a', '/a/b'] })
  })

  it('what was cut is gone from the clipboard once the transfer started', async () => {
    await machines({ panelOn: 'm2' })
    setClipboard({ machine: 'm1', op: 'move', paths: ['/a'] })
    answer(PLAN, planned())
    answer(START, started())
    await openMenu('/in/d')
    await pick('Paste')
    expect(sent(START)).toHaveLength(1)
    expect(clipboard.value).toBeNull()
  })

  it('what was cut stays when the transfer did not start', async () => {
    await machines({ panelOn: 'm2' })
    setClipboard({ machine: 'm1', op: 'move', paths: ['/a'] })
    answer(PLAN, error(409, 'MACHINE_UNAVAILABLE', "Machine m1 can't be used now."))
    await openMenu('/in/d')
    await pick('Paste')
    expect(clipboard.value).toEqual({ machine: 'm1', op: 'move', paths: ['/a'] })
  })

  it('more than a transfer takes: says so without asking the core', async () => {
    await machines({ panelOn: 'm2' })
    const many = Array.from({ length: 1001 }, (_, i) => `/r/f${i}`)
    setClipboard({ machine: 'm1', op: 'copy', paths: many })
    await openMenu('/in/d')
    await pick('Paste')
    expect(transferCalls()).toEqual([])
    expect(byTest('file-notice-text').text()).toBe('Copied 0 of 1001. 1001 failed.')
    await byTest('file-notice-details').trigger('click')
    expect(wrapper.findAll('[data-test=file-notice-list] li')[0]?.text()).toBe(
      'f0 — Select at most 1000 items to paste.',
    )
  })
})

describe('two pastes planned at once (V13)', () => {
  it('shows the wait until both plans are made', async () => {
    await machines()
    const planning = () => wrapper.find('[data-test=transfer-planning]')
    const first = later()
    const second = later()
    answer(PLAN, first.reply, second.reply)
    answer(START, started())
    const one = planAndStart('copy', 'm1', ['/a'], 'm2', '/in')
    const two = planAndStart('copy', 'm1', ['/b'], 'm2', '/in')
    await settle()
    first.give(planned())
    expect(await one).toBe(true)
    await settle()
    expect(planning().exists()).toBe(true)
    second.give(planned({ plan: 'P2' }))
    expect(await two).toBe(true)
    await settle()
    expect(planning().exists()).toBe(false)
  })
})

describe('two pastes asking about the trash (V10)', () => {
  it('asks one after the other; answering the first does not answer the second', async () => {
    await machines()
    const first = later()
    const second = later()
    answer(PLAN, first.reply, second.reply)
    answer(START, started('P1'), started('P2'))
    const one = planAndStart('move', 'm1', ['/mnt/share/x'], 'm2', '/in')
    const two = planAndStart('move', 'm1', ['/mnt/share/y'], 'm2', '/in')
    await settle()
    first.give(planned({ noTrash: ['/mnt/share/x'] }))
    await settle()
    second.give(planned({ plan: 'P2', noTrash: ['/mnt/share/y'] }))
    await settle()
    const items = () =>
      [...(dialog()?.querySelectorAll('[data-test=no-trash-item]') ?? [])].map((li) =>
        li.textContent?.trim(),
      )
    expect(items()).toEqual(['x'])
    await press('Keep originals')
    expect(await one).toBe(true)
    expect(items()).toEqual(['y'])
    await press('Delete originals permanently')
    expect(await two).toBe(true)
    expect(sent(START)).toEqual([
      { plan: 'P1', answers: {}, noTrash: 'keep' },
      { plan: 'P2', answers: {}, noTrash: 'delete' },
    ])
  })
})
