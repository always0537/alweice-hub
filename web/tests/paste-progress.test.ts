// The paste jobs at the bottom of the files panel (PRD-38 C6b): how far each got and Cancel, the
// notice once it ends, the tabs of a move following the items, and an answer to its conflicts
// that fails (V5–V7, V14).
import { flushPromises } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { addPane } from '../src/files/extraPanes'
import { panes } from '../src/files/panes'
import { setClipboard } from '../src/files/clipboard'
import { resetConflicts } from '../src/files/conflicts'
import type { Job } from '../src/files/jobs'
import { RETARGET_CHANNEL } from '../src/files/manage'
import { hideNotice, noticeState } from '../src/files/notice'
import { resetPasteResults } from '../src/files/pasteResults'
import { resetTree } from '../src/files/tree'
import { clearSelection } from '../src/files/treeActions'
import { closeRightPanel, resetRightPanel } from '../src/workspace/layout'
import {
  answer,
  calls,
  error,
  FakeBroadcastChannel,
  lastSocket,
  settle,
  useFakeCore,
  wrapper,
} from './harness'
import {
  byTest,
  dir,
  file,
  hello,
  iconName,
  itemOf,
  LIST,
  openMenu,
  openPanel,
  page,
  pick,
  remote,
  signedIn,
} from './tree-helpers'

useFakeCore()

beforeEach(() => {
  resetRightPanel()
  resetTree()
  clearSelection()
  setClipboard(null)
  resetPasteResults()
  seq = 0
})
afterEach(() => {
  panes.extra = []
  closeRightPanel()
  setClipboard(null)
  hideNotice()
  resetConflicts()
})

const job = (id: string, over: Partial<Job> = {}): Job => ({
  id,
  op: 'copy',
  dest: '/w/p/docs',
  state: 'running',
  conflicts: [],
  done: 0,
  ok: 0,
  total: 0,
  bytes: 0,
  totalBytes: 0,
  current: null,
  results: [],
  at: 1,
  ...over,
})

let seq = 0
async function jobEvent(j: Job, machine = 'local') {
  lastSocket().serverSend({
    machine,
    seq: ++seq,
    type: 'files.job',
    session: null,
    data: { job: j },
  })
  await settle()
}

const P = page('/w/p', [dir('docs'), file('a.txt'), file('b.txt')], { parent: '/w' })

async function local() {
  signedIn()
  answer(LIST('/w/p'), P)
  answer('POST /api/files/jobs/J1/dismiss', { status: 204 })
  await openPanel()
  await hello({})
}

const progress = () => byTest('paste-progress')
const lines = () => wrapper.findAll('[data-test=paste-text]').map((t) => t.text())
const posts = () =>
  calls.filter((c) => c.method === 'POST' && c.path.startsWith('/api/files/jobs')).map((c) => c.path)
const noticeText = () => byTest('file-notice-text').text()
async function details() {
  await byTest('file-notice-details').trigger('click')
  return wrapper.findAll('[data-test=file-notice-list] li').map((li) => li.text())
}

describe('how far it got (V5)', () => {
  it('the item it is on of how many, and the sizes; Cancel stops it', async () => {
    await local()
    expect(progress().exists()).toBe(false)
    // Progress goes by `done`, which takes in what was skipped or failed; not by `ok`.
    await jobEvent(
      job('J1', { done: 3, ok: 1, total: 10, bytes: 1048576, totalBytes: 4194304 }),
    )
    expect(lines()).toEqual(['Copying 4 of 10 · 1.0 MB / 4.0 MB'])
    // Outside the tree, which only gets shorter.
    expect(wrapper.get('[data-test=tree]').element.contains(progress().element)).toBe(false)

    await jobEvent(job('J1', { done: 10, total: 10, bytes: 10, totalBytes: 10 }))
    expect(lines()).toEqual(['Copying 10 of 10 · 10 B / 10 B'])

    answer('POST /api/files/jobs/J1/cancel', { status: 200, body: { job: job('J1') } })
    expect(iconName(byTest('paste-cancel'))).toBe('Cancel')
    expect(byTest('paste-cancel').attributes('data-tip')).toBe('Cancel')
    await byTest('paste-cancel').trigger('click')
    await flushPromises()
    expect(posts()).toContain('/api/files/jobs/J1/cancel')
  })

  it('a Cancel that fails says why; one for a job already gone says nothing', async () => {
    await local()
    await jobEvent(job('J1', { done: 1, total: 3 }))
    answer('POST /api/files/jobs/J1/cancel', error(500, 'FAILED', 'Something went wrong.'))
    await byTest('paste-cancel').trigger('click')
    await flushPromises()
    expect(await details()).toEqual(['docs — Something went wrong.'])

    hideNotice()
    answer('POST /api/files/jobs/J1/cancel', error(404, 'JOB_NOT_FOUND', 'No such job.'))
    await byTest('paste-cancel').trigger('click')
    await flushPromises()
    expect(byTest('file-notice').exists()).toBe(false)
  })

  it('a move says Moving; checking and asking count from what is done', async () => {
    await local()
    await jobEvent(job('J2', { op: 'move', state: 'checking', total: 0 }))
    expect(lines()).toEqual(['Moving 0 of 0 · 0 B / 0 B'])
    await jobEvent(
      job('J2', { op: 'move', state: 'running', done: 3, total: 10, bytes: 1048576, totalBytes: 4194304 }),
    )
    expect(lines()).toEqual(['Moving 4 of 10 · 1.0 MB / 4.0 MB'])
    // Its question waits unanswered meanwhile.
    answer('POST /api/files/jobs/J3/answer', 'pending')
    await jobEvent(
      job('J3', {
        state: 'asking',
        total: 5,
        totalBytes: 2048,
        conflicts: [{ rel: 'a.txt', existing: 'file', incoming: 'file' }],
      }),
    )
    expect(lines()).toEqual(['Moving 4 of 10 · 1.0 MB / 4.0 MB', 'Copying 0 of 5 · 0 B / 2.0 KB'])
  })
})

describe('the end (V6)', () => {
  it('all done: the line goes, the notice says how many, the job is dismissed', async () => {
    await local()
    await jobEvent(job('J1', { done: 1, total: 3 }))
    await jobEvent(job('J1', { state: 'done', done: 3, ok: 3, total: 3 }))
    expect(progress().exists()).toBe(false)
    expect(noticeText()).toBe('Copied 3 items.')
    expect(posts()).toEqual(['/api/files/jobs/J1/dismiss'])
    // Told once.
    await jobEvent(job('J1', { state: 'done', done: 3, ok: 3, total: 3 }))
    expect(posts()).toEqual(['/api/files/jobs/J1/dismiss'])
  })

  it('what failed is listed in Details by its last name', async () => {
    await local()
    await jobEvent(job('J1', { done: 1, total: 3 }))
    await jobEvent(
      job('J1', {
        state: 'done',
        done: 3,
        ok: 2,
        total: 3,
        results: [{ rel: 'd/a.txt', error: { code: 'IN_USE', message: 'in use' } }],
      }),
    )
    expect(noticeText()).toBe('Copied 2 of 3. 1 failed.')
    expect(await details()).toEqual(['a.txt — in use by another program'])
    expect(posts()).toEqual(['/api/files/jobs/J1/dismiss'])
  })

  it('a move says the same, by what it put there', async () => {
    answer('POST /api/files/jobs/J2/dismiss', { status: 204 })
    await local()
    await jobEvent(job('J2', { op: 'move', done: 1, total: 3 }))
    await jobEvent(
      job('J2', {
        op: 'move',
        state: 'done',
        done: 3,
        ok: 2,
        total: 3,
        results: [{ rel: 'a.txt', error: { code: 'IN_USE', message: 'in use' } }],
      }),
    )
    expect(noticeText()).toBe('Moved 2 of 3. 1 failed.')
  })

  it('a copy cancelled after a failure counts what it got through of all it had', async () => {
    await local()
    await jobEvent(job('J1', { done: 1, total: 5 }))
    await jobEvent(
      job('J1', {
        state: 'cancelled',
        done: 2,
        ok: 2,
        total: 5,
        results: [{ rel: 'a.txt', error: { code: 'IN_USE', message: 'in use' } }],
      }),
    )
    expect(noticeText()).toBe('Copied 2 of 5. 1 failed.')
  })

  it('cancelled: what was done is told, and it is dismissed', async () => {
    await local()
    await jobEvent(job('J1', { op: 'move', done: 1, total: 3 }))
    await jobEvent(job('J1', { op: 'move', state: 'cancelled', done: 2, ok: 2, total: 3 }))
    expect(progress().exists()).toBe(false)
    expect(noticeText()).toBe('Moved 2 of 3.')
    expect(posts()).toEqual(['/api/files/jobs/J1/dismiss'])
  })

  it('a job ended before the page was opened is told as the list is read', async () => {
    signedIn()
    answer(LIST('/w/p'), P)
    answer('GET /api/files/jobs', {
      status: 200,
      body: { jobs: [job('J1', { state: 'done', done: 1, ok: 1, total: 1 })] },
    })
    answer('POST /api/files/jobs/J1/dismiss', { status: 204 })
    await openPanel()
    expect(noticeText()).toBe('Copied 1 item.')
    expect(posts()).toContain('/api/files/jobs/J1/dismiss')
  })

  it('one item pasted here is named', async () => {
    await local()
    await openMenu('/w/p/a.txt')
    await pick('Copy')
    answer('POST /api/files/jobs', { status: 200, body: { job: job('J1', { state: 'checking' }) } })
    await openMenu('/w/p/docs')
    await pick('Paste')
    await jobEvent(job('J1', { state: 'done', done: 1, ok: 1, total: 1 }))
    expect(noticeText()).toBe('Copied a.txt.')
  })
})

describe('what the notice counts (PRD38-S9)', () => {
  const HERE = page(
    '/w/p',
    [dir('docs'), dir('src'), file('a.txt'), file('b.txt'), file('c.txt')],
    { parent: '/w' },
  )
  const failed = (rel: string, code = 'IN_USE') => ({ rel, error: { code, message: code } })

  async function here() {
    signedIn()
    answer(LIST('/w/p'), HERE)
    answer('POST /api/files/jobs/J1/dismiss', { status: 204 })
    await openPanel()
    await hello({})
  }

  /** Copies or cuts `names` in /w/p and pastes them into docs, as job J1. */
  async function paste(op: 'Copy' | 'Cut', names: string[]) {
    await here()
    if (names.length === 1) {
      await openMenu(`/w/p/${names[0]}`)
      await pick(op)
    } else {
      for (const name of names) await itemOf(`/w/p/${name}`).trigger('click', { ctrlKey: true })
      await settle()
      await wrapper
        .get(`[data-test=selection-bar] [data-action=${op.toLowerCase()}]`)
        .trigger('click')
      await settle()
    }
    const kind = op === 'Cut' ? 'move' : 'copy'
    answer('POST /api/files/jobs', {
      status: 200,
      body: { job: job('J1', { op: kind, state: 'checking' }) },
    })
    await openMenu('/w/p/docs')
    await pick('Paste')
    return kind
  }

  it('one folder copied whole is named, not counted by its files (V1)', async () => {
    const op = await paste('Copy', ['src'])
    await jobEvent(job('J1', { op, state: 'done', done: 2, ok: 2, total: 2 }))
    expect(noticeText()).toBe('Copied src.')
  })

  it('three files copied are counted (V2)', async () => {
    const op = await paste('Copy', ['a.txt', 'b.txt', 'c.txt'])
    await jobEvent(job('J1', { op, state: 'done', done: 3, ok: 3, total: 3 }))
    expect(noticeText()).toBe('Copied 3 items.')
  })

  it('a folder that failed to move whole is one failed, none moved (V3)', async () => {
    const op = await paste('Cut', ['src'])
    await jobEvent(
      job('J1', {
        op,
        state: 'done',
        done: 10,
        ok: 0,
        total: 10,
        results: [failed('src', 'SKIPPED_NEW_CONFLICT')],
      }),
    )
    expect(noticeText()).toBe('Moved 0 of 1. 1 failed.')
    expect(byTest('file-notice-details').exists()).toBe(true)
  })

  it('a file moved but not deleted is not counted as moved (V4)', async () => {
    const op = await paste('Cut', ['a.txt', 'b.txt', 'c.txt'])
    await jobEvent(
      job('J1', {
        op,
        state: 'done',
        done: 3,
        ok: 2,
        total: 3,
        results: [failed('b.txt', 'PERMISSION_DENIED')],
      }),
    )
    expect(noticeText()).toBe('Moved 2 of 3. 1 failed.')
  })

  it('what was skipped is not counted; the sources say what was done (V5)', async () => {
    const op = await paste('Copy', ['a.txt', 'b.txt', 'c.txt'])
    await jobEvent(job('J1', { op, state: 'done', done: 3, ok: 2, total: 3 }))
    expect(noticeText()).toBe('Copied 3 items.')
  })

  it('all skipped: nothing to tell (V5)', async () => {
    const op = await paste('Copy', ['src'])
    await jobEvent(job('J1', { op, state: 'done', done: 2, ok: 0, total: 2 }))
    expect(byTest('file-notice').exists()).toBe(false)
    expect(posts()).toContain('/api/files/jobs/J1/dismiss')
  })

  it("another window's job is counted by the files it put there (V6)", async () => {
    await here()
    await jobEvent(job('J1', { state: 'done', done: 4, ok: 4, total: 4 }))
    expect(noticeText()).toBe('Copied 4 items.')
    hideNotice()
    answer('POST /api/files/jobs/J2/dismiss', { status: 204 })
    await jobEvent(job('J2', { state: 'done', done: 4, ok: 1, total: 4 }))
    expect(noticeText()).toBe('Copied 1 item.')
  })

  it('cancelled part way: what it put there of all it had, not the sources (V9)', async () => {
    const op = await paste('Copy', ['a.txt', 'b.txt', 'c.txt'])
    await jobEvent(job('J1', { op, state: 'cancelled', done: 1, ok: 1, total: 3 }))
    expect(noticeText()).toBe('Copied 1 of 3.')
  })

  it('one folder cancelled part way is not named as copied (V9)', async () => {
    const op = await paste('Copy', ['src'])
    await jobEvent(job('J1', { op, state: 'cancelled', done: 2, ok: 2, total: 5 }))
    expect(noticeText()).toBe('Copied 2 of 5.')
  })

  it('files that failed in a copied folder: the files on both sides (V7)', async () => {
    const op = await paste('Copy', ['src'])
    await jobEvent(
      job('J1', {
        op,
        state: 'done',
        done: 5,
        ok: 3,
        total: 5,
        results: [failed('src/f2'), failed('src/f4')],
      }),
    )
    expect(noticeText()).toBe('Copied 3 of 5. 2 failed.')
  })
})

describe('after a move (V7)', () => {
  const heard: unknown[] = []
  beforeEach(() => {
    heard.length = 0
  })
  function listen() {
    const other = new FakeBroadcastChannel(RETARGET_CHANNEL)
    other.addEventListener('message', (e) => heard.push(e.data))
  }

  async function paste(op: 'Cut' | 'Copy') {
    await local()
    listen()
    await itemOf('/w/p/a.txt').trigger('click', { ctrlKey: true })
    await itemOf('/w/p/b.txt').trigger('click', { ctrlKey: true })
    await settle()
    await wrapper.get(`[data-test=selection-bar] [data-action=${op.toLowerCase()}]`).trigger('click')
    await settle()
    const kind = op === 'Cut' ? 'move' : 'copy'
    answer('POST /api/files/jobs', {
      status: 200,
      body: { job: job('J1', { op: kind, state: 'checking' }) },
    })
    await openMenu('/w/p/docs')
    await pick('Paste')
    return kind
  }

  it('the tabs of each item moved whole follow it; one that failed in part stays', async () => {
    const op = await paste('Cut')
    await jobEvent(
      job('J1', {
        op,
        state: 'done',
        // b.txt, refused before the work began, is counted in neither.
        done: 1,
        ok: 1,
        total: 1,
        results: [{ rel: 'b.txt', error: { code: 'PATH_LOCKED', message: 'Hub needs this.' } }],
      }),
    )
    expect(heard).toEqual([{ machine: 'local', from: '/w/p/a.txt', to: '/w/p/docs/a.txt' }])
    expect(noticeText()).toBe('Moved 1 of 2. 1 failed.')
  })

  it('a source gone before the move began is told as failed, the rest as moved', async () => {
    const op = await paste('Cut')
    await jobEvent(
      job('J1', {
        op,
        state: 'done',
        done: 1,
        ok: 1,
        total: 1,
        results: [{ rel: 'b.txt', error: { code: 'ITEM_GONE', message: 'no longer here' } }],
      }),
    )
    expect(noticeText()).toBe('Moved 1 of 2. 1 failed.')
  })

  it('not for a copy', async () => {
    const op = await paste('Copy')
    await jobEvent(job('J1', { op, state: 'done', done: 2, ok: 2, total: 2 }))
    expect(heard).toEqual([])
  })

  it('also when the job ends before its start is answered', async () => {
    await local()
    listen()
    await openMenu('/w/p/a.txt')
    await pick('Cut')
    let give!: (r: { status: number; body: unknown }) => void
    answer('POST /api/files/jobs', {
      later: new Promise((resolve) => (give = resolve)),
    })
    await openMenu('/w/p/docs')
    await pick('Paste')
    await jobEvent(job('J1', { op: 'move', state: 'done', done: 1, ok: 1, total: 1 }))
    expect(heard).toEqual([])
    give({ status: 200, body: { job: job('J1', { op: 'move', state: 'checking' }) } })
    await settle()
    expect(heard).toEqual([{ machine: 'local', from: '/w/p/a.txt', to: '/w/p/docs/a.txt' }])
    expect(noticeText()).toBe('Moved a.txt.')
  })
})

describe('an answer to its conflicts that fails (V14)', () => {
  const asking = job('J1', {
    state: 'asking',
    total: 1,
    conflicts: [{ rel: 'a.txt', existing: 'file', incoming: 'file' }],
  })
  const dialog = () => document.querySelector('dialog[open]')
  const title = () => dialog()?.querySelector('h2')?.textContent?.trim() ?? null
  async function press(text: string) {
    const b = [...(dialog()?.querySelectorAll('button') ?? [])].find(
      (x) => (x.textContent?.trim() || x.getAttribute('aria-label')) === text,
    )
    if (!b) throw new Error(`no button "${text}"`)
    b.click()
    await settle()
  }
  const reads = () => calls.filter((c) => c.method === 'GET' && c.path === '/api/files/jobs').length
  const remoteReads = () =>
    calls.filter((c) => c.method === 'GET' && c.path === '/api/machines/m1/api/files/jobs').length

  async function asked() {
    signedIn()
    answer(LIST('/w/p'), P)
    answer('GET /api/files/jobs', { status: 200, body: { jobs: [asking] } })
    await openPanel()
    await hello({})
    expect(title()).toBe('a.txt already exists here.')
  }

  it("says the core's reason, reads the list again, and asks again", async () => {
    await asked()
    answer('POST /api/files/jobs/J1/answer', error(500, 'FAILED', 'Something went wrong.'))
    const before = reads()
    await press('Replace')
    expect(noticeText()).toBe('Copied 0 of 1. 1 failed.')
    expect(await details()).toEqual(['docs — Something went wrong.'])
    expect(reads()).toBe(before + 1)
    expect(title()).toBe('a.txt already exists here.')
  })

  it("another machine not answering: says it can't be reached, and asks again", async () => {
    remote()
    answer(LIST('/r/x', 0, 'm1'), page('/r/x', [dir('d')], { parent: '/r' }))
    answer('GET /api/machines/m1/api/files/jobs', {
      status: 200,
      body: { jobs: [{ ...asking, dest: '/r/x/d' }] },
    })
    await openPanel('/m/m1/sessions/S9')
    await hello()
    expect(title()).toBe('a.txt already exists here.')
    answer('POST /api/machines/m1/api/files/jobs/J1/answer', 'network-error')
    const before = remoteReads()
    await press('Replace')
    expect(await details()).toEqual(["d — Can't reach this machine."])
    expect(remoteReads()).toBe(before + 1)
    expect(title()).toBe('a.txt already exists here.')
  })

  it("this machine not answering: the notice says it can't be reached", async () => {
    await asked()
    answer('POST /api/files/jobs/J1/answer', 'network-error')
    await press('Replace')
    expect(noticeState.notice?.details).toEqual([
      { name: 'docs', reason: "Can't reach this machine." },
    ])
  })

  it('a cancel that fails is told the same way', async () => {
    await asked()
    answer('POST /api/files/jobs/J1/cancel', error(500, 'FAILED', 'Something went wrong.'))
    await press('Close')
    expect(await details()).toEqual(['docs — Something went wrong.'])
    expect(title()).toBe('a.txt already exists here.')
  })

  it('a job that stopped asking says nothing', async () => {
    await asked()
    answer('POST /api/files/jobs/J1/answer', error(409, 'JOB_NOT_ASKING', 'Not asking.'))
    answer('GET /api/files/jobs', { status: 200, body: { jobs: [job('J1', { total: 1 })] } })
    await press('Replace')
    expect(byTest('file-notice').exists()).toBe(false)
    expect(dialog()).toBeNull()
  })
})

describe('the machines of every list (PRD-43)', () => {
  it('the jobs of each show once, however many lists are on it', async () => {
    remote()
    answer(LIST('/w/p'), P)
    answer(LIST('/r', 0, 'm1'), page('/r', []))
    answer(LIST('/s', 0, 'm1'), page('/s', []))
    await openPanel()
    await hello()
    addPane({ machine: 'm1', path: '/r' })
    await settle()
    await jobEvent(job('J1', { done: 1, total: 3 }), 'm1')
    expect(lines()).toEqual(['Copying 2 of 3 · 0 B / 0 B'])
    addPane({ machine: 'm1', path: '/s' })
    await settle()
    expect(wrapper.findAll('[data-test=paste-progress]')).toHaveLength(1)
    expect(lines()).toHaveLength(1)

    // Ids are each machine's own.
    await jobEvent(job('J1', { op: 'move', done: 0, total: 9 }))
    expect(lines()).toEqual(['Moving 1 of 9 · 0 B / 0 B', 'Copying 2 of 3 · 0 B / 0 B'])
    answer('POST /api/machines/m1/api/files/jobs/J1/cancel', { status: 204 })
    await wrapper.findAll('[data-test=paste-cancel]')[1]!.trigger('click')
    await flushPromises()
    expect(calls.at(-1)?.path).toBe('/api/machines/m1/api/files/jobs/J1/cancel')
  })
})
