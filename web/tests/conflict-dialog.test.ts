// Asking about name conflicts (PRD-38): the dialog one question at a time, the questions of the
// panel machine's paste jobs, and the restore that asks before it puts items back.
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { defineComponent, h } from 'vue'
import type { MachineView } from '../src/api'
import ConflictDialog from '../src/components/files/ConflictDialog.vue'
import FileNotice from '../src/components/files/FileNotice.vue'
import JobQuestions from '../src/components/files/JobQuestions.vue'
import { startEvents, stopEvents } from '../src/events'
import { askConflicts, resetConflicts, type ConflictQuestion } from '../src/files/conflicts'
import { type Job, resetJobs } from '../src/files/jobs'
import { restoreAsking } from '../src/files/manage'
import { hideNotice } from '../src/files/notice'
import { panes } from '../src/files/panes'
import { machinesState } from '../src/machines'
import { session } from '../src/session'
import { closeRightPanel, openRightPanel, resetRightPanel } from '../src/workspace/layout'
import { answer, calls, lastSocket, useFakeCore } from './harness'

useFakeCore()

let w: VueWrapper | null = null

function show(...parts: unknown[]) {
  const Shown = defineComponent({ render: () => parts.map((p) => h(p as never)) })
  w = mount(Shown, { attachTo: document.body })
}

beforeEach(() => {
  session.phase = 'ready'
  session.signedIn = true
  resetRightPanel()
})

afterEach(() => {
  w?.unmount()
  w = null
  resetConflicts()
  resetJobs()
  hideNotice()
  stopEvents()
  closeRightPanel()
  panes.main.location = null
  panes.extra = []
  machinesState.list = []
})

const q = (key: string, name = key): ConflictQuestion => ({
  key,
  name,
  existing: 'file',
  incoming: 'file',
})

const dialog = () => document.querySelector('dialog[open]')
const title = () => dialog()?.querySelector('h2')?.textContent?.trim() ?? null
const buttonsIn = (el: Element | null) =>
  [...(el?.querySelectorAll('footer button') ?? [])].map((b) => b.textContent?.trim())

async function press(text: string) {
  const b = [...(dialog()?.querySelectorAll('button') ?? [])].find(
    (x) => (x.textContent?.trim() || x.getAttribute('aria-label')) === text,
  )
  if (!b) throw new Error(`no button "${text}"`)
  b.click()
  await flushPromises()
}

async function check(label: string) {
  const box = [...(dialog()?.querySelectorAll('label') ?? [])].find(
    (l) => l.textContent?.trim() === label,
  )
  const input = box?.querySelector('input') as HTMLInputElement | null
  if (!input) throw new Error(`no box "${label}"`)
  input.checked = true
  input.dispatchEvent(new Event('change'))
  await flushPromises()
}

describe('askConflicts', () => {
  it('asks one at a time, the question as the title', async () => {
    show(ConflictDialog)
    const p = askConflicts([q('a.txt'), q('sub/b.txt', 'b.txt')])
    await flushPromises()
    expect(title()).toBe('a.txt already exists here.')
    expect(buttonsIn(dialog())).toEqual(['Replace', 'Keep both', 'Skip'])
    expect(dialog()!.textContent).toContain('Apply to the remaining conflicts')
    expect(dialog()!.querySelectorAll('p').length).toBe(0)
    await press('Keep both')
    expect(title()).toBe('b.txt already exists here.')
    await press('Skip')
    expect(await p).toEqual({ 'a.txt': 'keep', 'sub/b.txt': 'skip' })
    expect(dialog()).toBeNull()
  })

  it('gives the same answer to the rest when asked to', async () => {
    show(ConflictDialog)
    const p = askConflicts([q('a'), q('b'), q('c')])
    await flushPromises()
    await press('Keep both')
    await check('Apply to the remaining conflicts')
    await press('Replace')
    expect(await p).toEqual({ a: 'keep', b: 'replace', c: 'replace' })
    expect(dialog()).toBeNull()
  })

  it('is called off by closing it or by Escape', async () => {
    show(ConflictDialog)
    const closed = askConflicts([q('a'), q('b')])
    await flushPromises()
    await press('Close')
    expect(await closed).toBeNull()

    const escaped = askConflicts([q('a')])
    await flushPromises()
    dialog()!.dispatchEvent(new Event('cancel', { cancelable: true }))
    await flushPromises()
    expect(await escaped).toBeNull()
    expect(dialog()).toBeNull()
  })

  it('closes when its signal aborts, and leaves one waiting unasked', async () => {
    show(ConflictDialog)
    const first = new AbortController()
    const second = new AbortController()
    const a = askConflicts([q('a')], { signal: first.signal })
    const b = askConflicts([q('b')], { signal: second.signal })
    const c = askConflicts([q('c')])
    await flushPromises()
    expect(title()).toBe('a already exists here.')
    second.abort()
    expect(await b).toBeNull()
    first.abort()
    expect(await a).toBeNull()
    await flushPromises()
    expect(title()).toBe('c already exists here.')
    await press('Skip')
    expect(await c).toEqual({ c: 'skip' })
  })
})

describe('JobQuestions', () => {
  const m1: MachineView = {
    id: 'm1',
    name: 'box',
    target: 'wc@box',
    os: 'linux',
    state: 'connected',
    reason: null,
    actions: [],
    warnings: [],
    compatible: true,
    remoteVersion: '0.9.0',
    remoteApi: 1,
    features: ['files', 'files-manage'],
  }
  const job = (id: string, state: Job['state']): Job => ({
    id,
    op: 'copy',
    dest: '/w/to',
    state,
    conflicts: [
      { rel: 'a.txt', existing: 'file', incoming: 'file' },
      { rel: 'd/b.txt', existing: 'file', incoming: 'file' },
    ],
    done: 0,
    ok: 0,
    total: 2,
    bytes: 0,
    totalBytes: 2,
    current: null,
    results: [],
    at: 1,
  })
  let seq = 0
  const jobEvent = (j: Job, machine = 'm1') =>
    lastSocket().serverSend({
      machine,
      seq: ++seq,
      type: 'files.job',
      session: null,
      data: { job: j },
    })
  const posts = () => calls.filter((c) => c.method === 'POST').map((c) => [c.path, c.body])

  beforeEach(() => {
    machinesState.list = [m1]
    panes.main.location = { machine: 'm1', root: '/w', expanded: [] }
    openRightPanel()
    startEvents(0, 'R0')
    lastSocket().serverOpen()
  })

  it("asks about an asking job of the panel's machine, and sends the answers", async () => {
    answer('GET /api/machines/m1/api/files/jobs', {
      status: 200,
      body: { jobs: [job('J1', 'asking')] },
    })
    answer('POST /api/machines/m1/api/files/jobs/J1/answer', {
      status: 200,
      body: { job: job('J1', 'running') },
    })
    show(JobQuestions, ConflictDialog)
    await flushPromises()
    expect(title()).toBe('a.txt already exists here.')
    await press('Replace')
    expect(title()).toBe('b.txt already exists here.')
    await press('Skip')
    expect(posts()).toEqual([
      [
        '/api/machines/m1/api/files/jobs/J1/answer',
        JSON.stringify({ answers: { 'a.txt': 'replace', 'd/b.txt': 'skip' } }),
      ],
    ])
    expect(dialog()).toBeNull()
  })

  it('cancels the job when the dialog is closed', async () => {
    answer('GET /api/machines/m1/api/files/jobs', {
      status: 200,
      body: { jobs: [job('J1', 'asking')] },
    })
    answer('POST /api/machines/m1/api/files/jobs/J1/cancel', {
      status: 200,
      body: { job: job('J1', 'cancelled') },
    })
    show(JobQuestions, ConflictDialog)
    await flushPromises()
    await press('Close')
    expect(posts()).toEqual([['/api/machines/m1/api/files/jobs/J1/cancel', undefined]])
  })

  it('closes without cancelling when another window answered', async () => {
    answer('GET /api/machines/m1/api/files/jobs', {
      status: 200,
      body: { jobs: [job('J1', 'asking')] },
    })
    show(JobQuestions, ConflictDialog)
    await flushPromises()
    expect(dialog()).not.toBeNull()
    jobEvent(job('J1', 'running'))
    await flushPromises()
    expect(dialog()).toBeNull()
    expect(posts()).toEqual([])
  })

  it("leaves other machines' jobs, and waits for the panel to open", async () => {
    answer('GET /api/machines/m1/api/files/jobs', { status: 200, body: { jobs: [] } })
    closeRightPanel()
    show(JobQuestions, ConflictDialog)
    await flushPromises()
    jobEvent(job('J7', 'asking'), 'local')
    await flushPromises()
    expect(dialog()).toBeNull()
    openRightPanel()
    await flushPromises()
    jobEvent(job('J7', 'asking'), 'local')
    await flushPromises()
    expect(dialog()).toBeNull()

    closeRightPanel()
    await flushPromises()
    jobEvent(job('J1', 'asking'))
    await flushPromises()
    expect(dialog()).toBeNull()
    openRightPanel()
    await flushPromises()
    expect(title()).toBe('a.txt already exists here.')
  })

  it('asks for the machines of every list, one job at a time and each once', async () => {
    const list = (id: string, machine: string) => ({
      id,
      location: { machine, root: '/w', expanded: [] },
      scrollTop: 0,
      moves: 0,
    })
    panes.main.location!.machine = 'local'
    panes.extra = [list('p1', 'm1'), list('p2', 'm1')]
    for (const at of ['', '/api/machines/m1']) {
      answer(`GET ${at}/api/files/jobs`, { status: 200, body: { jobs: [job('J1', 'asking')] } })
      answer(`POST ${at}/api/files/jobs/J1/cancel`, {
        status: 200,
        body: { job: job('J1', 'cancelled') },
      })
    }
    show(JobQuestions, ConflictDialog)
    await flushPromises()
    expect(document.querySelectorAll('dialog[open]')).toHaveLength(1)
    await press('Close')
    await flushPromises()
    expect(posts().map(([path]) => path)).toEqual(['/api/files/jobs/J1/cancel'])
    expect(dialog()).not.toBeNull()
    await press('Close')
    await flushPromises()
    expect(posts().map(([path]) => path)).toEqual([
      '/api/files/jobs/J1/cancel',
      '/api/machines/m1/api/files/jobs/J1/cancel',
    ])
    expect(dialog()).toBeNull()
  })
})

describe('restoreAsking', () => {
  const RESTORE = 'POST /api/files/trash/restore'
  const nameOf = () => 'report.md'
  const restores = () => calls.filter((c) => `${c.method} ${c.path}` === RESTORE)
  const noticeText = () => document.querySelector('[data-test=file-notice-text]')?.textContent

  it('restores at once without conflicts', async () => {
    show(ConflictDialog, FileNotice)
    answer(RESTORE, { status: 200, body: { items: [{ id: 'A', path: '/w/report.md' }] } })
    await restoreAsking('local', ['A'], nameOf)
    await flushPromises()
    expect(restores()).toHaveLength(1)
    expect(noticeText()).toBe('Restored report.md.')
  })

  it('asks about the conflicts, then sends the answers', async () => {
    show(ConflictDialog, FileNotice)
    answer(
      RESTORE,
      {
        status: 200,
        body: {
          conflicts: [
            { id: 'A', rel: '', existing: 'file', incoming: 'file' },
            { id: 'A', rel: 'sub/x.txt', existing: 'file', incoming: 'file' },
          ],
        },
      },
      { status: 200, body: { items: [{ id: 'A', path: '/w/report (2).md' }] } },
    )
    const p = restoreAsking('local', ['A'], nameOf)
    await flushPromises()
    expect(title()).toBe('report.md already exists here.')
    await press('Keep both')
    expect(title()).toBe('x.txt already exists here.')
    await press('Skip')
    await p
    expect(restores().map((c) => c.body)).toEqual([
      '{"ids":["A"]}',
      JSON.stringify({ ids: ['A'], answers: { A: 'keep', 'A/sub/x.txt': 'skip' } }),
    ])
    await flushPromises()
    expect(noticeText()).toBe('Restored report.md.')
  })

  it('sends nothing more and says nothing when the dialog is closed', async () => {
    show(ConflictDialog, FileNotice)
    answer(RESTORE, {
      status: 200,
      body: { conflicts: [{ id: 'A', rel: '', existing: 'file', incoming: 'file' }] },
    })
    const p = restoreAsking('local', ['A'], nameOf)
    await flushPromises()
    await press('Close')
    await p
    expect(restores()).toHaveLength(1)
    expect(noticeText()).toBeUndefined()
  })

  it('says nothing when everything was skipped', async () => {
    show(ConflictDialog, FileNotice)
    answer(
      RESTORE,
      {
        status: 200,
        body: { conflicts: [{ id: 'A', rel: '', existing: 'file', incoming: 'file' }] },
      },
      { status: 200, body: { items: [] } },
    )
    const p = restoreAsking('local', ['A'], nameOf)
    await flushPromises()
    await press('Skip')
    await p
    await flushPromises()
    expect(restores()).toHaveLength(2)
    expect(noticeText()).toBeUndefined()
  })

  it('says what failed', async () => {
    show(ConflictDialog, FileNotice)
    answer(RESTORE, {
      status: 200,
      body: {
        items: [{ id: 'A', error: { code: 'PERMISSION_DENIED', message: 'Permission denied.' } }],
      },
    })
    await restoreAsking('local', ['A'], nameOf)
    await flushPromises()
    expect(noticeText()).toBe('Restored 0 of 1. 1 failed.')
  })
})
