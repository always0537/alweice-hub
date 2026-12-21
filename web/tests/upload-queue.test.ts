// Uploading a batch (PRD-38 S7): the plan asked first, conflicts asked all at once, the files
// sent one at a time, names the core changed, progress, cancelling, errors, batches waiting,
// and the folder read again (V2–V8, V10).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { resetConflicts } from '../src/files/conflicts'
import type { Conflict, UploadPlan } from '../src/files/manage'
import { hideNotice, noticeState } from '../src/files/notice'
import { resetTree } from '../src/files/tree'
import { startUpload, type UploadEntry } from '../src/files/uploads'
import { closeRightPanel, resetRightPanel } from '../src/workspace/layout'
import { answer, FakeXhr, settle, useFakeCore } from './harness'
import { dir, file, LIST, openPanel, page, sent, signedIn } from './tree-helpers'

useFakeCore()

beforeEach(() => {
  vi.stubGlobal('XMLHttpRequest', FakeXhr)
  resetRightPanel()
  resetTree()
  resetConflicts()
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
