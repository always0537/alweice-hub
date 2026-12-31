import { computed, onScopeDispose, reactive, watch } from 'vue'
import { ApiError, request, SLOW_TIMEOUT_MS, TIMEOUT_MS } from './api'
import { onAgentEvent, onResync } from './events'
import { panelReady } from './files/panel'
import { onRemoteTick } from './remoteClock'
import { whyOf } from './services'
import { texts } from './texts'
import { showToast } from './toast'
import { detached } from './windows/me'
import { isViewShown } from './workspace/rightView'

export type Reason =
  | 'draft'
  | 'noPermission'
  | 'conflicts'
  | 'changesRequested'
  | 'buildFailed'
  | 'buildRunning'
  | 'needsApproval'
  | 'openTasks'
  | 'behind'
  | 'other'

export type Method = 'squash' | 'merge' | 'rebase'

export interface Person {
  name: string
  status: 'approved' | 'changes' | 'waiting'
  me: boolean
}

export interface Pull {
  key: string
  host: string
  repo: string
  number: number
  title: string
  author: string
  url: string | null
  updatedAt: number
  mine: boolean
  head: string | null
  merge: 'yes' | 'no' | 'checking'
  reasons: Reason[]
  said: string | null
  build: 'running' | 'failed' | 'passed' | null
  canApprove: boolean
  methods: Method[]
  canDeleteBranch: boolean
  target: string | null
  people: Person[]
}

export interface PullHost {
  id: string
  name: string
  readAt: number | null
  problem: string | null
}

export interface PullList {
  updating: boolean
  hosts: PullHost[]
  pulls: Pull[]
}

export interface PullDetails {
  files: number | null
  added: number | null
  removed: number | null
}

export interface Choosing {
  key: string
  seen: Pick<Pull, 'head' | 'updatedAt'>
  index: number
  method: Method | null
  deleteBranch: boolean
}

export interface Note {
  text: string
  isFailure: boolean
  asksToCheck: boolean
  isOver: (now: Pull) => boolean
}

const fresh = () => ({
  list: null as PullList | null,
  open: new Set<string>(),
  choosing: null as Choosing | null,
  busy: new Set<string>(),
  notes: new Map<string, Note>(),
})

export const pullsState = reactive(fresh())

const QUIETLY = { quiet: true, apiErrors: true }

let asked = 0
let shown = 0
let isReadOwed = false
let epoch = 0

function ignoreEarlierReads(): void {
  shown = ++asked
}

export function resetPulls(): void {
  epoch++
  Object.assign(pullsState, fresh())
  ignoreEarlierReads()
  isReadOwed = false
}

const pullOf = (key: string): Pull | undefined =>
  pullsState.list?.pulls.find((pull) => pull.key === key)

export const pullsInOrder = computed(() => {
  const pulls = pullsState.list?.pulls ?? []
  const { choosing } = pullsState
  const held = pulls.find(({ key }) => key === choosing?.key)
  if (!choosing || !held) return pulls
  const others = pulls.filter((pull) => pull !== held)
  return [...others.slice(0, choosing.index), held, ...others.slice(choosing.index)]
})

function takeList(list: PullList): void {
  pullsState.list = list
  const { open, notes, choosing } = pullsState
  for (const key of open) if (!pullOf(key)) open.delete(key)
  for (const [key, { isOver }] of notes) {
    const pull = pullOf(key)
    if (!pull || isOver(pull)) notes.delete(key)
  }
  if (choosing && !pullOf(choosing.key)) pullsState.choosing = null
  stopChoosingWhenOutdated()
}

function mayHaveNewCommits(seen: Choosing['seen'], now: Pull): boolean {
  if (seen.head === null || now.head === null) return seen.updatedAt !== now.updatedAt
  return seen.head !== now.head
}

function stopChoosingWhenOutdated(): void {
  const { choosing, busy } = pullsState
  if (!choosing || busy.has(choosing.key)) return
  const now = pullOf(choosing.key)
  if (now && mayHaveNewCommits(choosing.seen, now)) sayNewCommits(choosing.key)
}

function sayNewCommits(key: string): void {
  if (pullsState.choosing?.key === key) pullsState.choosing = null
  note(key, texts.newCommits, { asksToCheck: true })
}

function note(key: string, text: string, more: Partial<Note> = {}): void {
  if (!pullOf(key)) return
  const failure = { text, isFailure: true, asksToCheck: false, isOver: () => false }
  pullsState.notes.set(key, { ...failure, ...more })
}

function differsFrom(before: Pull | undefined): (now: Pull) => boolean {
  const was = JSON.stringify(before)
  return (now) => JSON.stringify(now) !== was
}

async function readPulls(): Promise<void> {
  const mine = ++asked
  isReadOwed = false
  try {
    const res = await request('GET', '/api/pulls', undefined, TIMEOUT_MS, QUIETLY)
    const list = (await res.json()) as PullList
    if (mine < shown) return
    shown = mine
    takeList(list)
  } catch {
    if (mine === asked) isReadOwed = true
  }
}

export async function refreshPulls(maxAge: number): Promise<void> {
  if (isReadOwed) void readPulls()
  await request('POST', '/api/pulls/refresh', { maxAge }, TIMEOUT_MS, QUIETLY).catch(() => {})
}

export function choosePull(pull: Pull): void {
  if (!canMerge(pull) || pullsState.busy.has(pull.key)) return
  pullsState.notes.delete(pull.key)
  pullsState.choosing = {
    key: pull.key,
    seen: { head: pull.head, updatedAt: pull.updatedAt },
    index: pullsInOrder.value.findIndex(({ key }) => key === pull.key),
    method: null,
    deleteBranch: true,
  }
}

export function stopChoosing(): void {
  const { choosing, busy, notes } = pullsState
  if (!choosing || busy.has(choosing.key)) return
  notes.delete(choosing.key)
  pullsState.choosing = null
}

export function methodOf({ method }: Choosing, { methods }: Pull): Method | null {
  if (method !== null && methods.includes(method)) return method
  return methods.includes('squash') ? 'squash' : (methods[0] ?? null)
}

function changePulls(change: (pulls: Pull[]) => Pull[]): void {
  ignoreEarlierReads()
  const { list } = pullsState
  if (list) takeList({ ...list, pulls: change(list.pulls) })
  void readPulls()
}

const dropPull = (key: string): void =>
  changePulls((pulls) => pulls.filter((pull) => pull.key !== key))

const hasMyApproval = ({ people }: Pull): boolean =>
  people.some(({ me, status }) => me && status === 'approved')

const approvedByMe = (pull: Pull): Pull => ({
  ...pull,
  canApprove: false,
  people: pull.people.map((person) => (person.me ? { ...person, status: 'approved' } : person)),
})

function takeFailure({ key }: Pull, what: 'merge' | 'approve', e: unknown): void {
  const code = e instanceof ApiError ? e.code : null
  if (code === 'PULL_GONE') return dropPull(key)
  if (code === 'NEW_COMMITS') sayNewCommits(key)
  else if (code === 'BUSY') {
    note(key, whyOf(e), { isFailure: false, isOver: differsFrom(pullOf(key)) })
  } else note(key, whyOf(e), what === 'approve' ? { isOver: hasMyApproval } : {})
  if (code === null || code === 'NEW_COMMITS') void readPulls()
  if (code === 'BUSY' || code === 'NOT_KNOWN') void refreshPulls(0)
}

async function act<T>(pull: Pull, what: 'merge' | 'approve', how: object): Promise<T | null> {
  const { key, head, updatedAt } = pull
  const { busy, notes } = pullsState
  if (busy.has(key)) return null
  const mine = epoch
  busy.add(key)
  notes.delete(key)
  try {
    const body = { key, head, updatedAt, ...how }
    const res = await request('POST', `/api/pulls/${what}`, body, ACT_TIMEOUT_MS, QUIETLY)
    const answer = (await res.json()) as T
    return mine === epoch ? answer : null
  } catch (e) {
    if (mine === epoch) takeFailure(pull, what, e)
    return null
  } finally {
    busy.delete(key)
    stopChoosingWhenOutdated()
  }
}

export async function mergePull(pull: Pull): Promise<void> {
  const { choosing } = pullsState
  if (choosing?.key !== pull.key || !canMerge(pull)) return
  const done = await act<{ branchProblem: string | null }>(pull, 'merge', {
    method: methodOf(choosing, pull),
    deleteBranch: pull.canDeleteBranch && choosing.deleteBranch,
  })
  if (done === null) return
  dropPull(pull.key)
  if (done.branchProblem !== null) showToast(texts.branchNotDeleted(done.branchProblem))
}

export async function approvePull(pull: Pull): Promise<void> {
  if (!pull.canApprove || !isReadable(pull)) return
  const done = await act(pull, 'approve', {})
  if (done === null) return
  changePulls((pulls) => pulls.map((now) => (now.key === pull.key ? approvedByMe(now) : now)))
}

export function togglePull(key: string): void {
  const { open, notes } = pullsState
  if (open.delete(key)) return
  open.add(key)
  if (notes.get(key)?.asksToCheck) notes.delete(key)
}

export async function readDetails(key: string): Promise<PullDetails | null> {
  const path = `/api/pulls/details?key=${encodeURIComponent(key)}`
  try {
    const res = await request('GET', path, undefined, SLOW_TIMEOUT_MS, QUIETLY)
    return (await res.json()) as PullDetails
  } catch {
    return null
  }
}

const ACT_TIMEOUT_MS = 90_000
const SEEN_MAX_AGE = 45
const UNSEEN_MAX_AGE = 240

export function startPulls(): void {
  const isRunning = computed(() => panelReady() && !detached.value)
  const readWhileRunning = () => {
    if (isRunning.value) void readPulls()
  }
  watch(isRunning, readWhileRunning, { immediate: true })
  const stops = [
    onAgentEvent(({ type, machine }) => {
      if (type === 'pulls.changed' && machine === 'local') readWhileRunning()
    }),
    onResync(readWhileRunning),
    onRemoteTick(() => void refreshPulls(isViewShown('pulls') ? SEEN_MAX_AGE : UNSEEN_MAX_AGE)),
  ]
  onScopeDispose(() => stops.forEach((stop) => stop()))
}

export const hasGitHost = (): boolean | null =>
  pullsState.list === null ? null : pullsState.list.hosts.length > 0

export const hostOf = (pull: Pull): PullHost | undefined =>
  pullsState.list?.hosts.find(({ id }) => id === pull.host)

export const isReadable = (pull: Pull): boolean => hostOf(pull)?.problem === null

export const canMerge = (pull: Pull): boolean => pull.merge === 'yes' && isReadable(pull)

export function actionOf({ merge, canApprove }: Pull): 'merge' | 'approve' | null {
  if (merge === 'yes') return 'merge'
  return canApprove ? 'approve' : null
}

export const countToDealWith = (): number =>
  pullsState.list?.pulls.filter((pull) => isReadable(pull) && actionOf(pull) !== null).length ?? 0

export interface Obstacle {
  text: string
  tone: 'bad' | 'open' | 'quiet'
}

const BAD: Reason[] = ['conflicts', 'changesRequested', 'buildFailed']

function textOf(reason: Reason, { said, target }: Pull): string {
  if (reason === 'behind') return texts.pullBehind(target)
  if (reason === 'other') return said ?? texts.cantMergeYet
  return texts.pullReason[reason]
}

export function obstaclesOf(pull: Pull): Obstacle[] {
  if (pull.merge === 'yes') return []
  if (pull.merge === 'checking') return [{ text: texts.pullChecking, tone: 'quiet' }]
  const reasons: Reason[] = pull.reasons.length === 0 ? ['other'] : pull.reasons
  return reasons.map((reason) => ({
    text: textOf(reason, pull),
    tone: BAD.includes(reason) ? 'bad' : 'open',
  }))
}
