// Uploading a batch (PRD-38 S7): the plan asked first, conflicts asked all at once, the files
// sent one at a time, names the core changed, progress, cancelling, errors, batches waiting,
// and the folder read again (V2–V8, V10).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { resetConflicts } from '../src/files/conflicts'
import type { Conflict, UploadPlan } from '../src/files/manage'
import { hideNotice, noticeState } from '../src/files/notice'
import { panes, setMachine, toggleExpanded } from '../src/files/panes'
import { resetTree } from '../src/files/tree'
import { resetUploads, startUpload, type UploadEntry } from '../src/files/uploads'
import { closeRightPanel, resetRightPanel } from '../src/workspace/layout'
import { answer, FakeXhr, settle, useFakeCore, wrapper } from './harness'
import {
  dir,
  file,
  hello,
  iconName,
  LIST,
  listed,
  openPanel,
  page,
  remote,
  sent,
  signedIn,
} from './tree-helpers'

useFakeCore()

beforeEach(() => {
  vi.stubGlobal('XMLHttpRequest', FakeXhr)
  resetRightPanel()
  resetTree()
  resetConflicts()
  resetUploads()
  hideNotice()
})
afterEach(() => {
  vi.unstubAllGlobals()
  closeRightPanel()
})

const D = '/w/p'
const PLAN = 'POST /api/files/upload/plan'

const entry = (rel: string, size = 1): UploadEntry => ({
  rel,
  kind: 'file',
  size,
  file: new File([new Uint8Array(size)], rel.split('/').at(-1)!),
})

/** The plan that names every item as sent, with `conflicts`. */
const planOf = (rels: string[], conflicts: Conflict[] = []): UploadPlan => ({
  items: rels.map((rel) => ({ rel, target: rel, renamed: false })),
  conflicts,
})

async function panel(plan: UploadPlan) {
  signedIn()
  answer(LIST(D), page(D, [dir('docs'), file('x.txt')], { parent: '/w' }))
  answer(PLAN, { status: 200, body: plan })
  await openPanel()
}

/** What each upload request asked for: its path and what to do on a conflict. */
const puts = () =>
  FakeXhr.all.map((x) => {
    const q = new URL(x.url, 'http://h').searchParams
    return { path: q.get('path'), conflict: q.get('conflict') }
  })

const dialog = () => document.body.querySelector('[data-test=conflict-dialog]')
async function reply(answer: 'replace' | 'keep' | 'skip') {
  document.body.querySelector<HTMLElement>(`[data-test=conflict-${answer}]`)!.click()
  await settle()
}

const notice = () => noticeState.notice
const details = () => notice()?.details.map((d) => `${d.name} — ${d.reason}`)

describe('the plan (V2)', () => {
  it('no conflicts: the plan, then each file in turn once the one before is done', async () => {
    await panel(planOf(['a.txt', 'b.png']))
    startUpload('local', D, [entry('a.txt', 3), entry('b.png', 5)])
    await settle()
    expect(sent(PLAN)).toEqual([
      {
        dest: D,
        items: [
          { rel: 'a.txt', kind: 'file', size: 3 },
          { rel: 'b.png', kind: 'file', size: 5 },
        ],
      },
    ])
    expect(puts()).toEqual([{ path: '/w/p/a.txt', conflict: 'fail' }])
    expect(FakeXhr.last().method).toBe('PUT')
    FakeXhr.last().respond(200, { path: '/w/p/a.txt' })
    await settle()
    expect(puts()).toEqual([
      { path: '/w/p/a.txt', conflict: 'fail' },
      { path: '/w/p/b.png', conflict: 'fail' },
    ])
    FakeXhr.last().respond(200, { path: '/w/p/b.png' })
    await settle()
    expect(notice()?.text).toBe('Uploaded 2 items.')
  })
})

describe('conflicts (V3)', () => {
  const rels = ['shots/x.png', 'shots/y.png', 'a.txt']
  const conflicts: Conflict[] = [
    { rel: 'a.txt', existing: 'file', incoming: 'file' },
    { rel: 'shots', existing: 'file', incoming: 'dir' },
  ]

  it('all asked first; skipped not sent; a folder kept beside a file moves the rest', async () => {
    await panel(planOf(rels, conflicts))
    startUpload('local', D, rels.map((r) => entry(r)))
    await settle()
    expect(dialog()?.textContent).toContain('a.txt already exists here.')
    expect(FakeXhr.all).toEqual([])
    await reply('skip')
    expect(dialog()?.textContent).toContain('shots already exists here.')
    await reply('keep')
    expect(dialog()).toBeNull()
    expect(puts()).toEqual([{ path: '/w/p/shots/x.png', conflict: 'keep' }])
    FakeXhr.last().respond(200, {
      path: '/w/p/shots (1)/x.png',
      dirRenamed: { from: '/w/p/shots', to: '/w/p/shots (1)' },
    })
    await settle()
    expect(puts()[1]).toEqual({ path: '/w/p/shots (1)/y.png', conflict: 'fail' })
    FakeXhr.last().respond(200, { path: '/w/p/shots (1)/y.png' })
    await settle()
    expect(puts()).toHaveLength(2)
    expect(notice()?.text).toBe('Uploaded 2 items.')
  })

  it('the question closed: nothing is sent', async () => {
    await panel(planOf(rels, conflicts))
    startUpload('local', D, rels.map((r) => entry(r)))
    await settle()
    expect(dialog()).not.toBeNull()
    resetConflicts()
    await settle()
    expect(FakeXhr.all).toEqual([])
    expect(notice()).toBeNull()
  })
})

describe('names the core changed (V4)', () => {
  it('a name not allowed there is sent as planned and listed', async () => {
    await panel({ items: [{ rel: 'a:b.png', target: 'a_b.png', renamed: true }], conflicts: [] })
    startUpload('local', D, [entry('a:b.png')])
    await settle()
    expect(puts()).toEqual([{ path: '/w/p/a_b.png', conflict: 'fail' }])
    FakeXhr.last().respond(200, { path: '/w/p/a_b.png' })
    await settle()
    expect(notice()?.text).toBe('Uploaded 1 of 1.')
    expect(details()).toEqual(['a:b.png — saved as a_b.png'])
  })

  it('both kept: the name the core gave is listed', async () => {
    await panel(planOf(['x.txt'], [{ rel: 'x.txt', existing: 'file', incoming: 'file' }]))
    startUpload('local', D, [entry('x.txt')])
    await settle()
    await reply('keep')
    expect(puts()).toEqual([{ path: '/w/p/x.txt', conflict: 'keep' }])
    FakeXhr.last().respond(200, { path: '/w/p/x (1).txt' })
    await settle()
    expect(notice()?.text).toBe('Uploaded 1 of 1.')
    expect(details()).toEqual(['x.txt — saved as x (1).txt'])
  })
})

const MB = 1048576
const progressText = () => wrapper.find('[data-test=upload-progress-text]')
const failure = (code: string, message = code) => ({ error: { code, message } })

describe('progress (V5)', () => {
  it('which file of how many, its name, and the bytes of the batch sent', async () => {
    await panel(planOf(['a.bin', 'b.bin', 'c.bin']))
    startUpload('local', D, ['a.bin', 'b.bin', 'c.bin'].map((r) => entry(r, MB)))
    await settle()
    expect(progressText().text()).toBe('Uploading 1 of 3 · a.bin · 0 B / 3.0 MB')
    FakeXhr.last().respond(200, { path: '/w/p/a.bin' })
    await settle()
    FakeXhr.last().progress(524288)
    await settle()
    expect(progressText().text()).toBe('Uploading 2 of 3 · b.bin · 1.5 MB / 3.0 MB')
  })
})

describe('cancelling (V6)', () => {
  it('stops the file being sent and sends no more; what was done stays done', async () => {
    await panel(planOf(['a.bin', 'b.bin', 'c.bin']))
    startUpload('local', D, ['a.bin', 'b.bin', 'c.bin'].map((r) => entry(r, MB)))
    await settle()
    FakeXhr.last().respond(200, { path: '/w/p/a.bin' })
    await settle()
    const cancel = wrapper.get('[data-test=upload-cancel]')
    expect(iconName(cancel)).toBe('Cancel')
    expect(cancel.attributes('data-tip')).toBe('Cancel')
    await cancel.trigger('click')
    await settle()
    expect(FakeXhr.all[1]!.aborted).toBe(true)
    expect(FakeXhr.all).toHaveLength(2)
    expect(notice()?.text).toBe('Uploaded 1 of 3.')
    expect(details()).toEqual([])
    expect(wrapper.find('[data-test=upload-progress]').exists()).toBe(false)
  })
})

describe('errors (V7)', () => {
  it('a file that fails is listed with why, and the rest are still sent', async () => {
    await panel(planOf(['a.txt', 'b.bin', 'c.bin']))
    startUpload('local', D, ['a.txt', 'b.bin', 'c.bin'].map((r) => entry(r)))
    await settle()
    FakeXhr.last().respond(409, failure('SKIPPED_NEW_CONFLICT'))
    await settle()
    FakeXhr.last().respond(507, failure('DISK_FULL'))
    await settle()
    FakeXhr.last().respond(200, { path: '/w/p/c.bin' })
    await settle()
    expect(FakeXhr.all).toHaveLength(3)
    expect(notice()?.text).toBe('Uploaded 1 of 3. 2 failed.')
    expect(details()).toEqual([
      'a.txt — skipped: a new item with this name appeared',
      'b.bin — disk is full',
    ])
  })

  it('the connection failing stops the rest, which are not listed', async () => {
    await panel(planOf(['a.txt', 'b.bin', 'c.bin']))
    startUpload('local', D, ['a.txt', 'b.bin', 'c.bin'].map((r) => entry(r)))
    await settle()
    FakeXhr.last().respond(200, { path: '/w/p/a.txt' })
    await settle()
    FakeXhr.last().fail()
    await settle()
    expect(FakeXhr.all).toHaveLength(2)
    expect(notice()?.text).toBe('Uploaded 1 of 3. 1 failed.')
    expect(details()).toEqual(['b.bin — The upload stopped.'])
  })

  it('a remote machine that signed in again: the same file once more', async () => {
    remote()
    answer(LIST('/r/x', 0, 'm1'), page('/r/x', [], { parent: '/r' }))
    answer('POST /api/machines/m1/api/files/upload/plan', {
      status: 200,
      body: planOf(['a.txt', 'b.bin', 'c.bin']),
    })
    await openPanel('/m/m1/sessions/S9')
    await hello()
    startUpload('m1', '/r/x', ['a.txt', 'b.bin', 'c.bin'].map((r) => entry(r)))
    await settle()
    const unreachable = failure('MACHINE_UNREACHABLE')
    FakeXhr.last().respond(424, unreachable)
    await settle()
    FakeXhr.last().respond(200, { path: '/r/x/a.txt' })
    await settle()
    FakeXhr.last().respond(424, unreachable)
    await settle()
    FakeXhr.last().respond(424, unreachable)
    await settle()
    FakeXhr.last().respond(200, { path: '/r/x/c.bin' })
    await settle()
    expect(puts().map((p) => p.path)).toEqual([
      '/r/x/a.txt',
      '/r/x/a.txt',
      '/r/x/b.bin',
      '/r/x/b.bin',
      '/r/x/c.bin',
    ])
    expect(FakeXhr.all[0]!.url).toMatch(/^\/api\/machines\/m1\/api\/files\/upload\?/)
    expect(notice()?.text).toBe('Uploaded 2 of 3. 1 failed.')
    expect(details()).toEqual(['b.bin — MACHINE_UNREACHABLE'])
  })
})

describe('batches waiting, and the panel elsewhere (V8)', () => {
  it('the next batch is planned once the one before is done; its count shows then', async () => {
    await panel(planOf(['a.bin', 'b.bin']))
    startUpload('local', D, [entry('a.bin'), entry('b.bin')])
    await settle()
    startUpload('local', D, [entry('c.bin')])
    await settle()
    expect(sent(PLAN)).toHaveLength(1)
    expect(progressText().text()).toMatch(/^Uploading 1 of 2 · a\.bin/)
    answer(PLAN, { status: 200, body: planOf(['c.bin']) })
    FakeXhr.last().respond(200, { path: '/w/p/a.bin' })
    await settle()
    expect(sent(PLAN)).toHaveLength(1)
    FakeXhr.last().respond(200, { path: '/w/p/b.bin' })
    await settle()
    expect(sent(PLAN)).toHaveLength(2)
    expect(progressText().text()).toMatch(/^Uploading 1 of 1 · c\.bin/)
  })

  it('the panel on another machine: the bar stays, and the files go where they were sent', async () => {
    remote()
    answer(LIST(D), page(D, [], { parent: '/w' }))
    answer(LIST('/r/x', 0, 'm1'), page('/r/x', [], { parent: '/r' }))
    answer(PLAN, { status: 200, body: planOf(['a.bin', 'b.bin']) })
    await openPanel()
    await hello()
    startUpload('local', D, [entry('a.bin'), entry('b.bin')])
    await settle()
    setMachine(panes.main, 'm1')
    await settle()
    expect(progressText().text()).toMatch(/^Uploading 1 of 2 · a\.bin/)
    FakeXhr.last().respond(200, { path: '/w/p/a.bin' })
    await settle()
    expect(progressText().text()).toMatch(/^Uploading 2 of 2 · b\.bin/)
    expect(FakeXhr.last().url).toMatch(/^\/api\/files\/upload\?path=%2Fw%2Fp%2Fb\.bin/)
  })
})

describe('reading the folder again (V10)', () => {
  it('the folder uploaded into, and the one a folder kept beside a file went in', async () => {
    signedIn()
    answer(LIST(D), page(D, [dir('docs')], { parent: '/w' }))
    answer(LIST('/w/p/docs'), page('/w/p/docs', [file('shots')], { parent: D }))
    answer(
      PLAN,
      {
        status: 200,
        body: planOf(['docs/shots/x.png'], [{ rel: 'docs/shots', existing: 'file', incoming: 'dir' }]),
      },
    )
    await openPanel()
    toggleExpanded(panes.main, '/w/p/docs')
    await settle()
    const [root, docs] = [listed(LIST(D)), listed(LIST('/w/p/docs'))]
    startUpload('local', D, [entry('docs/shots/x.png')])
    await settle()
    await reply('keep')
    FakeXhr.last().respond(200, {
      path: '/w/p/docs/shots (1)/x.png',
      dirRenamed: { from: '/w/p/docs/shots', to: '/w/p/docs/shots (1)' },
    })
    await settle()
    expect(listed(LIST(D))).toBe(root + 1)
    expect(listed(LIST('/w/p/docs'))).toBe(docs + 1)
  })
})
