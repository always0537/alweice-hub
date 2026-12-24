// The file management client (PRD-38 I16): the requests it makes, how it batches long lists, and
// what it makes of the answers.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { ApiError, type MachineView } from '../src/api'
import { startEvents, stopEvents } from '../src/events'
import {
  deleteForever,
  deletePaths,
  deleteTrashed,
  downloadMany,
  emptyTrash,
  filesManage,
  listTrash,
  mkdir,
  onTrashChanged,
  planUpload,
  rename,
  restore,
  UploadAborted,
  uploadFile,
} from '../src/files/manage'
import { lockState } from '../src/lock'
import { machinesState } from '../src/machines'
import { session } from '../src/session'
import { texts } from '../src/texts'
import { answer, calls, error, FakeXhr, lastSocket, useFakeCore } from './harness'

useFakeCore()

const machine = (id: string, over: Partial<MachineView> = {}): MachineView => ({
  id,
  name: id,
  target: `wc@${id}`,
  os: 'linux',
  state: 'connected',
  reason: null,
  actions: [],
  warnings: [],
  compatible: true,
  remoteVersion: '0.9.0',
  remoteApi: 1,
  features: ['files', 'files-manage'],
  ...over,
})

beforeEach(() => {
  session.phase = 'ready'
})

afterEach(() => {
  machinesState.list = []
})

const keys = () => calls.map((c) => `${c.method} ${c.path}`)
const bodyOf = (i: number) => JSON.parse(calls[i]!.body ?? 'null')
const bytes = (s: string | undefined) => new TextEncoder().encode(s ?? '').length
const caught = (p: Promise<unknown>) =>
  p.then(
    () => {
      throw new Error('it did not throw')
    },
    (e: unknown) => e,
  )

describe('filesManage', () => {
  it('is ok on this machine and on a remote Hub that manages files', () => {
    machinesState.list = [machine('m1')]
    expect(filesManage('local')).toBe('ok')
    expect(filesManage('m1')).toBe('ok')
  })

  it('is outdated on a Hub that only reads files', () => {
    machinesState.list = [machine('m1', { features: ['files'] }), machine('m2', { features: [] })]
    expect(filesManage('m1')).toBe('outdated')
    expect(filesManage('m2')).toBe('outdated')
  })

  it('is offline while the machine is not connected or not compatible', () => {
    machinesState.list = [machine('m1', { state: 'offline' }), machine('m2', { compatible: false })]
    expect(filesManage('m1')).toBe('offline')
    expect(filesManage('m2')).toBe('offline')
    expect(filesManage('gone')).toBe('offline')
  })

  it('says which Hub to update', () => {
    expect(texts.filesManageOutdated('B', '0.8.2')).toBe(
      'B runs Hub 0.8.2. Update it in Machines to manage its files.',
    )
  })
})

describe('mkdir and rename', () => {
  it('ask this machine or another one and give the new path', async () => {
    answer('POST /api/files/mkdir', { status: 200, body: { path: '/w/new' } })
    expect(await mkdir('local', '/w', 'new')).toBe('/w/new')
    answer('POST /api/machines/m1/api/files/rename', {
      status: 200,
      body: { path: '/w/b' },
    })
    expect(await rename('m1', '/w/a', 'b')).toBe('/w/b')
    expect(keys()).toEqual(['POST /api/files/mkdir', 'POST /api/machines/m1/api/files/rename'])
    expect(bodyOf(0)).toEqual({ path: '/w', name: 'new' })
    expect(bodyOf(1)).toEqual({ path: '/w/a', name: 'b' })
  })

  it("throw the core's error", async () => {
    answer('POST /api/files/mkdir', error(409, 'NAME_TAKEN', 'An item named new is already here.'))
    const e = await caught(mkdir('local', '/w', 'new'))
    expect(e).toBeInstanceOf(ApiError)
    expect((e as ApiError).code).toBe('NAME_TAKEN')
    expect((e as ApiError).message).toBe('An item named new is already here.')
  })

  it("show this machine's 500 as its reason, not as Can't reach", async () => {
    answer('POST /api/files/rename', error(500, 'FAILED', "Couldn't rename it."))
    const e = await caught(rename('local', '/w/a', 'b'))
    expect(e).toBeInstanceOf(ApiError)
    expect((e as ApiError).code).toBe('FAILED')
    expect(session.phase).toBe('ready')
  })

  it("still show Can't reach for this machine's 500 without an error body", async () => {
    answer('POST /api/files/rename', { status: 500 })
    await caught(rename('local', '/w/a', 'b'))
    expect(session.phase).toBe('unreachable')
  })
})

describe('deletePaths', () => {
  const deleted = (paths: string[]) => ({
    status: 200,
    body: { items: paths.map((path) => ({ path, trashId: `t-${path}` })) },
  })

  it('sends at most 1000 paths a request', async () => {
    const paths = Array.from({ length: 2500 }, (_, i) => `/w/${i}`)
    answer(
      'POST /api/files/delete',
      deleted(paths.slice(0, 1000)),
      deleted(paths.slice(1000, 2000)),
      deleted(paths.slice(2000)),
    )
    const items = await deletePaths('local', paths, true)
    expect(calls.map((_, i) => bodyOf(i).paths.length)).toEqual([1000, 1000, 500])
    expect(calls.every((_, i) => bodyOf(i).forever === true)).toBe(true)
    expect(items.map((i) => i.path)).toEqual(paths)
  })

  it('keeps each request under 48 KiB, in order', async () => {
    const paths = Array.from(
      { length: 1000 },
      (_, i) => `/w/${String(i).padStart(4, '0')}/${'x'.repeat(90)}`,
    )
    expect(new TextEncoder().encode(JSON.stringify(paths[0])).length).toBe(100)
    answer('POST /api/files/delete', { status: 200, body: { items: [] } })
    await deletePaths('local', paths)
    expect(calls.length).toBeGreaterThanOrEqual(3)
    for (const c of calls) expect(bytes(c.body)).toBeLessThanOrEqual(49152)
    expect(calls.flatMap((_, i) => bodyOf(i).paths)).toEqual(paths)
    expect(bodyOf(0).forever).toBe(false)
  })

  it('counts a batch that failed as a whole as that error for each item, and goes on', async () => {
    const paths = Array.from({ length: 2500 }, (_, i) => `/w/${i}`)
    answer(
      'POST /api/files/delete',
      deleted(paths.slice(0, 1000)),
      error(413, 'PAYLOAD_TOO_LARGE', 'Too large.'),
      deleted(paths.slice(2000)),
    )
    const items = await deletePaths('local', paths)
    expect(calls).toHaveLength(3)
    expect(items.map((i) => i.path)).toEqual(paths)
    expect(items[999]!.error).toBeUndefined()
    expect(items.slice(1000, 2000).every((i) => i.error?.code === 'PAYLOAD_TOO_LARGE')).toBe(true)
    expect(items[2000]!.trashId).toBe('t-/w/2000')
  })

  it('waits as long as it takes to delete permanently, not for the trash', async () => {
    vi.useFakeTimers()
    try {
      answer('POST /api/files/delete', 'pending')
      let trash: unknown = null
      let gone: unknown = null
      void deletePaths('local', ['/w/a']).then((r) => (trash = r))
      void deletePaths('local', ['/w/b'], true).then((r) => (gone = r))
      await vi.advanceTimersByTimeAsync(3_600_000)
      expect(trash).toMatchObject([{ path: '/w/a', error: { code: 'UNREACHABLE' } }])
      expect(gone).toBeNull()
    } finally {
      vi.useRealTimers()
    }
  })

  it('counts a machine it cannot reach as UNREACHABLE', async () => {
    answer('POST /api/files/delete', 'network-error')
    const items = await deletePaths('local', ['/w/a'])
    expect(items).toEqual([
      {
        path: '/w/a',
        error: { code: 'UNREACHABLE', message: "Can't reach this machine." },
      },
    ])
  })
})

describe('the trash', () => {
  it('lists, restores and deletes for good', async () => {
    const item = {
      id: 'A',
      name: 'report.md',
      original: '/w/report.md',
      kind: 'file',
      size: 3,
      at: 1,
      reason: 'deleted',
    }
    answer('GET /api/machines/m1/api/files/trash', {
      status: 200,
      body: { items: [item] },
    })
    expect(await listTrash('m1')).toEqual([item])

    const conflicts = {
      conflicts: [{ id: 'A', rel: '', existing: 'file', incoming: 'file' }],
    }
    const done = { items: [{ id: 'A', path: '/w/report.md' }] }
    answer(
      'POST /api/files/trash/restore',
      { status: 200, body: conflicts },
      { status: 200, body: done },
    )
    expect(await restore('local', ['A'])).toEqual(conflicts)
    expect(await restore('local', ['A'], { A: 'keep' })).toEqual(done)

    answer('POST /api/files/trash/delete', { status: 200, body: {} })
    await deleteForever('local', ['A', 'B'])
    answer('POST /api/files/trash/empty', { status: 200, body: {} })
    await emptyTrash('local')

    expect(keys()).toEqual([
      'GET /api/machines/m1/api/files/trash',
      'POST /api/files/trash/restore',
      'POST /api/files/trash/restore',
      'POST /api/files/trash/delete',
      'POST /api/files/trash/empty',
    ])
    expect(calls[1]!.body).toBe('{"ids":["A"]}')
    expect(bodyOf(2)).toEqual({ ids: ['A'], answers: { A: 'keep' } })
    expect(bodyOf(3)).toEqual({ ids: ['A', 'B'] })
    expect(bodyOf(4)).toEqual({})
  })
})

describe('deleteTrashed', () => {
  it('sends at most 1000 ids a request, and gives those whose request failed', async () => {
    const ids = Array.from({ length: 2500 }, (_, i) => `t${i}`)
    const ok = { status: 200, body: {} }
    answer('POST /api/files/trash/delete', ok, error(500, 'FAILED', 'No.'), ok)
    const kept = await deleteTrashed('local', ids)
    expect(calls.flatMap((_, i) => bodyOf(i).ids)).toEqual(ids)
    expect(calls.map((_, i) => bodyOf(i).ids.length)).toEqual([1000, 1000, 500])
    expect([...kept]).toEqual(ids.slice(1000, 2000))
  })
})

describe('planUpload', () => {
  const items = Array.from({ length: 12000 }, (_, i) => ({
    rel: `f${i}`,
    kind: 'file' as const,
    size: i,
  }))
  const planned = (from: number, to: number, conflict: string) => ({
    status: 200,
    body: {
      items: items.slice(from, to).map((i) => ({ rel: i.rel, target: i.rel, renamed: false })),
      conflicts: [{ rel: conflict, existing: 'file', incoming: 'file' }],
    },
  })

  it('sends at most 5000 items or 48 KiB a request, and joins the answers', async () => {
    const replies = Array.from({ length: 30 }, (_, i) => planned(0, 0, `c${i}`))
    answer('POST /api/files/upload/plan', ...replies)
    const plan = await planUpload('local', '/w', items)
    const sent = calls.map((_, i) => bodyOf(i))
    expect(calls.length).toBeGreaterThan(2)
    expect(calls.length).toBeLessThan(30)
    expect(sent.flatMap((b) => b.items)).toEqual(items)
    expect(sent.every((b) => b.dest === '/w')).toBe(true)
    for (const b of sent) expect(b.items.length).toBeLessThanOrEqual(5000)
    for (const c of calls) expect(bytes(c.body)).toBeLessThanOrEqual(49152)
    expect(plan.conflicts.map((c) => c.rel)).toEqual(calls.map((_, i) => `c${i}`))
  })

  it('puts the items of every batch together in order', async () => {
    const few = items.slice(0, 3)
    answer('POST /api/files/upload/plan', planned(0, 3, 'f1'))
    expect(await planUpload('local', '/w', few)).toEqual({
      items: few.map((i) => ({ rel: i.rel, target: i.rel, renamed: false })),
      conflicts: [{ rel: 'f1', existing: 'file', incoming: 'file' }],
    })
  })

  it('fails as a whole when any batch fails', async () => {
    answer(
      'POST /api/files/upload/plan',
      planned(0, 0, 'a'),
      error(403, 'PATH_LOCKED', 'The Hub keeps its own files.'),
    )
    const e = await caught(planUpload('local', '/w', items))
    expect((e as ApiError).code).toBe('PATH_LOCKED')
    expect(calls).toHaveLength(2)
  })
})

describe('downloadMany', () => {
  let clicked: string[]

  beforeEach(() => {
    clicked = []
    vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (
      this: HTMLAnchorElement,
    ) {
      expect(this.hasAttribute('download')).toBe(true)
      clicked.push(this.getAttribute('href')!)
    })
  })

  afterEach(() => {
    vi.restoreAllMocks()
  })

  const longPaths = () =>
    Array.from({ length: 1000 }, (_, i) => `/w/${String(i).padStart(4, '0')}/${'x'.repeat(90)}`)

  it('takes a code, adds the rest to it in batches, then downloads it', async () => {
    const paths = longPaths()
    answer('POST /api/machines/m1/api/files/download/batch', {
      status: 200,
      body: { code: 'C1' },
    })
    await downloadMany('m1', paths)
    expect(calls.length).toBeGreaterThanOrEqual(3)
    expect(bodyOf(0).code).toBeUndefined()
    for (let i = 1; i < calls.length; i++) expect(bodyOf(i).code).toBe('C1')
    for (const c of calls) expect(bytes(c.body)).toBeLessThanOrEqual(49152)
    expect(calls.flatMap((_, i) => bodyOf(i).paths)).toEqual(paths)
    expect(clicked).toEqual(['/api/machines/m1/api/files/download?batch=C1'])
    expect(document.querySelectorAll('a[download]')).toHaveLength(0)
  })

  it('sends nothing for more than 1000 items', async () => {
    const paths = Array.from({ length: 1500 }, (_, i) => `/w/${i}`)
    const e = await caught(downloadMany('local', paths))
    expect(e).toBeInstanceOf(ApiError)
    expect((e as ApiError).code).toBe('TOO_MANY')
    expect((e as ApiError).message).toBe(texts.downloadTooMany(1000))
    expect(texts.downloadTooMany(1000)).toBe('Select at most 1000 items to download.')
    expect(calls).toHaveLength(0)
    expect(clicked).toEqual([])
  })

  it('starts again once when the code expired', async () => {
    const paths = longPaths()
    answer(
      'POST /api/files/download/batch',
      { status: 200, body: { code: 'C1' } },
      error(404, 'BATCH_GONE', 'That download expired.'),
      { status: 200, body: { code: 'C2' } },
    )
    await downloadMany('local', paths)
    expect(bodyOf(0).code).toBeUndefined()
    expect(bodyOf(1).code).toBe('C1')
    expect(bodyOf(2).code).toBeUndefined()
    for (let i = 3; i < calls.length; i++) expect(bodyOf(i).code).toBe('C2')
    expect(clicked).toEqual(['/api/files/download?batch=C2'])
  })

  it('gives up when the code expires again', async () => {
    answer(
      'POST /api/files/download/batch',
      { status: 200, body: { code: 'C1' } },
      error(404, 'BATCH_GONE', 'Gone.'),
      { status: 200, body: { code: 'C2' } },
      error(404, 'BATCH_GONE', 'Gone.'),
    )
    const e = await caught(downloadMany('local', longPaths()))
    expect((e as ApiError).code).toBe('BATCH_GONE')
    expect(clicked).toEqual([])
  })
})

describe('uploadFile', () => {
  beforeEach(() => {
    vi.stubGlobal('XMLHttpRequest', FakeXhr)
  })

  it('puts the file in one request and reports its progress', async () => {
    const seen: number[] = []
    const file = new File(['hello'], 'a b.txt')
    const up = uploadFile('m1', '/w/a b.txt', file, 'keep', (n) => seen.push(n))
    const xhr = FakeXhr.last()
    expect(xhr.method).toBe('PUT')
    expect(xhr.url).toBe('/api/machines/m1/api/files/upload?path=%2Fw%2Fa%20b.txt&conflict=keep')
    expect(xhr.headers).toEqual({
      'Content-Type': 'application/octet-stream',
      'X-Alweice-Upload': '1',
      'X-Requested-With': 'XMLHttpRequest',
    })
    expect(xhr.body).toBe(file)
    xhr.progress(2, 5)
    xhr.progress(5, 5)
    expect(seen).toEqual([2, 5])
    xhr.respond(200, { path: '/w/a b.txt', dirRenamed: { from: '/w/d', to: '/w/d (2)' } })
    expect(await up.done).toEqual({
      path: '/w/a b.txt',
      dirRenamed: { from: '/w/d', to: '/w/d (2)' },
    })
  })

  it('makes an empty folder without a body', async () => {
    const up = uploadFile('local', '/w/empty', null, 'fail', () => {})
    const xhr = FakeXhr.last()
    expect(xhr.url).toBe('/api/files/upload?path=%2Fw%2Fempty&conflict=fail&dir=1')
    expect(xhr.body).toBe(null)
    xhr.respond(200, { path: '/w/empty' })
    expect(await up.done).toEqual({ path: '/w/empty' })
  })

  it("throws the core's error", async () => {
    const up = uploadFile('local', '/w/a', new File(['x'], 'a'), 'fail', () => {})
    FakeXhr.last().respond(409, {
      error: { code: 'SKIPPED_NEW_CONFLICT', message: 'A new item with this name appeared.' },
    })
    const e = await caught(up.done)
    expect(e).toBeInstanceOf(ApiError)
    expect(e).toMatchObject({ status: 409, code: 'SKIPPED_NEW_CONFLICT' })
  })

  it("shows a full disk of this machine as its reason, not as Can't reach", async () => {
    const up = uploadFile('local', '/w/a', new File(['x'], 'a'), 'keep', () => {})
    FakeXhr.last().respond(507, { error: { code: 'DISK_FULL', message: 'The disk is full.' } })
    const e = await caught(up.done)
    expect(e).toMatchObject({ status: 507, code: 'DISK_FULL' })
    expect(session.phase).toBe('ready')
  })

  it('reads an answer without an error body as its status', async () => {
    const up = uploadFile('local', '/w/a', new File(['x'], 'a'), 'keep', () => {})
    FakeXhr.last().respond(500, undefined, 'Internal Server Error')
    const e = await caught(up.done)
    expect(e).toMatchObject({ status: 500, code: '', message: 'Internal Server Error' })
  })

  it('stops on abort', async () => {
    const up = uploadFile('local', '/w/a', new File(['x'], 'a'), 'keep', () => {})
    up.abort()
    expect(FakeXhr.last().aborted).toBe(true)
    expect(await caught(up.done)).toBeInstanceOf(UploadAborted)
  })

  it('says the upload stopped when the connection fails', async () => {
    const up = uploadFile('local', '/w/a', new File(['x'], 'a'), 'keep', () => {})
    FakeXhr.last().fail()
    const e = await caught(up.done)
    expect(e).toBeInstanceOf(ApiError)
    expect(e).toMatchObject({ code: 'UPLOAD_STOPPED', message: 'The upload stopped.' })
    expect(texts.uploadStopped).toBe('The upload stopped.')
  })

  it('locks the page on a 423, as any request does', async () => {
    session.signedIn = true
    const up = uploadFile('local', '/w/a', new File(['x'], 'a'), 'keep', () => {})
    FakeXhr.last().respond(423, { error: { code: 'LOCKED', message: 'The Hub is locked.' } })
    expect(await caught(up.done)).toMatchObject({ status: 423, code: 'LOCKED' })
    expect(lockState.locked).toBe(true)
    expect(session.signedIn).toBe(true)
  })
})

describe('onTrashChanged', () => {
  afterEach(() => {
    stopEvents()
  })

  let seq = 0
  const trashChanged = (machine: string) =>
    lastSocket().serverSend({ machine, seq: ++seq, type: 'files.trash', session: null, data: {} })

  it("hears its machine's trash change, until stopped", () => {
    startEvents(0, 'R0')
    lastSocket().serverOpen()
    let heard = 0
    const stop = onTrashChanged('m1', () => heard++)
    trashChanged('m1')
    expect(heard).toBe(1)
    trashChanged('local')
    trashChanged('m2')
    expect(heard).toBe(1)
    stop()
    trashChanged('m1')
    expect(heard).toBe(1)
  })
})
