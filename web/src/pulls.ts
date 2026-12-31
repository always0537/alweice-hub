import { computed, onScopeDispose, reactive, watch } from 'vue'
import { request, SLOW_TIMEOUT_MS, TIMEOUT_MS } from './api'
import { onAgentEvent, onResync } from './events'
import { panelReady } from './files/panel'
import { onRemoteTick } from './remoteClock'
import { texts } from './texts'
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
  methods: ('squash' | 'merge' | 'rebase')[]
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

const fresh = () => ({
  list: null as PullList | null,
  open: new Set<string>(),
})

export const pullsState = reactive(fresh())

const QUIETLY = { quiet: true, apiErrors: true }

let asked = 0
let shown = 0
let isReadOwed = false

function ignoreEarlierReads(): void {
  shown = ++asked
}

export function resetPulls(): void {
  Object.assign(pullsState, fresh())
  ignoreEarlierReads()
  isReadOwed = false
}

function takeList(list: PullList): void {
  pullsState.list = list
  const keys = new Set(list.pulls.map(({ key }) => key))
  for (const key of pullsState.open) if (!keys.has(key)) pullsState.open.delete(key)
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

export function togglePull(key: string): void {
  if (!pullsState.open.delete(key)) pullsState.open.add(key)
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
