// The editing state (PRD-40) under everything at once: typing, others writing and deleting the
// file, answers that are slow or lost, locking, and the user's choices, in orders nobody would
// think of. Whatever happened, once it is quiet the page and the disk must agree on what is
// unsaved, and nothing may go on asking. The sequences are made from fixed seeds, so a failure
// happens again; the seeds listed by number are ones that did fail once.
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { resetKeepalive } from '../src/files/edit/api'
import { type EditDoc, openEdit, resetEdits } from '../src/files/edit/edits'
import { lockState } from '../src/lock'
import { session } from '../src/session'
import { arrive, edit, type FakeFile, fakeFile } from './edit-helpers'
import { filesChanged, openEvents } from './file-tab-helpers'
import { answer, calls, state, useFakeCore } from './harness'

useFakeCore()

const STEPS = 24
const FAILED_ONCE = [15, 7070, 7524, 10339]
const SEEDS = [...FAILED_ONCE, ...Array.from({ length: 200 }, (_, i) => 20_000 + i)]
/** More requests than any sequence needs: something asks over and over. */
const TOO_MANY = 1000

beforeEach(() => {
  vi.useFakeTimers()
  session.phase = 'ready'
  resetKeepalive()
  answer('GET /api/auth/state', state(true, true))
  openEvents()
})
afterEach(() => {
  vi.useRealTimers()
})

function randomOf(seed: number): (n: number) => number {
  let s = seed * 7919
  return (n) => {
    s = (Math.imul(s, 1103515245) + 12345) & 0x7fffffff
    return (s >> 8) % n
  }
}

async function play(seed: number, file: FakeFile, doc: EditDoc, path: string) {
  const random = randomOf(seed)
  let saves: (() => void) | null = null
  let reads: (() => void) | null = null
  const type = () => {
    if (!doc.state) return
    const at = random(doc.state.doc.length + 1)
    edit(doc, at, at, String.fromCharCode(97 + random(26)))
  }
  const steps = [
    type,
    type,
    type,
    type,
    () => {
      const length = doc.state?.doc.length ?? 0
      if (length === 0) return
      const at = random(length)
      edit(doc, at, at + 1, '')
    },
    () => file.set(`T${random(3)}`),
    () => file.set('base'),
    () => file.remove(),
    () => file.loseSaves((['unwritten', 'written', null] as const)[random(3)]!),
    () => file.loseReads(random(2) === 0),
    () => {
      saves?.()
      saves = file.holdSaves()
    },
    () => {
      saves?.()
      saves = null
    },
    () => {
      reads?.()
      reads = file.holdReads()
    },
    () => {
      reads?.()
      reads = null
    },
    () => doc.discard(),
    () => void (doc.theirsHash ? doc.keepMine(doc.theirsHash) : doc.saveAgain()),
    () => void doc.useTheirs(),
    async () => {
      lockState.locked = true
      await arrive()
      lockState.locked = false
    },
    () => void doc.flush(),
  ]
  for (let i = 0; i < STEPS; i++) {
    await steps[random(steps.length)]!()
    if (random(2)) filesChanged(path)
    if (random(2)) await vi.advanceTimersByTimeAsync([0, 500, 1000, 5000][random(4)]!)
  }
  ;(saves as (() => void) | null)?.()
  ;(reads as (() => void) | null)?.()
  file.loseSaves(null)
  file.loseReads(false)
  await vi.advanceTimersByTimeAsync(60_000)
}

/** What is wrong once everything is quiet; `null` when nothing is. */
function wrong(file: FakeFile, doc: EditDoc): string | null {
  const kind = doc.notice?.kind ?? null
  if (doc.status === 'saving') return 'never saved'
  if (!file.there) return kind === null || kind === 'deleted' ? null : `gone, but ${kind}`
  if (kind === 'changed') return doc.theirsHash === file.hash ? null : 'not what the disk has'
  if (kind !== null) return `there, but ${kind}`
  return doc.phase === 'ready' && doc.text() === file.text ? null : 'shows what is not there'
}

it('the page and the disk agree in the end, and it is quiet', { timeout: 60_000 }, async () => {
  const failures: string[] = []
  for (const seed of SEEDS) {
    const path = `/w/${seed}`
    const file = fakeFile(path, 'base', seed % 5 === 0 ? { encoding: 'big5' } : {})
    // A loop of answers never lets the test go on: stopped from here, as the core cannot.
    const plain = globalThis.fetch
    const from = calls.length
    vi.stubGlobal('fetch', (...args: Parameters<typeof fetch>) =>
      calls.length - from > TOO_MANY ? new Promise(() => {}) : plain(...args),
    )
    const doc = openEdit('local', path)
    await arrive()
    await play(seed, file, doc, path)
    const { length } = file.saves
    const reads = file.reads.length
    await vi.advanceTimersByTimeAsync(20_000)
    const busy = file.saves.length + file.reads.length > length + reads
    const looped = calls.length - from > TOO_MANY
    const what = looped ? 'asks over and over' : busy ? 'not quiet' : wrong(file, doc)
    if (what) failures.push(`${seed}: ${what}`)
    vi.stubGlobal('fetch', plain)
    resetEdits()
    lockState.locked = false
  }
  expect(failures).toEqual([])
})
