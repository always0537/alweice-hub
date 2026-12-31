import { nextTick, reactive, watch } from 'vue'
import { ApiError, getHubInfo, listMachines, setQuietAll, type UpdateResult } from './api'
import { machinesState, setUpdateInfo } from './machines'
import { session } from './session'
import { texts } from './texts'
import { showToast } from './toast'
import { closeDialog } from './ui'
import { isInstalling, isUnderway, resultText, updateOf } from './update'

export const POLL_MS = 2000

export const localUpdateState = reactive({ waiting: false })

/** Loading the page again; a test replaces it (jsdom cannot). */
export const page = {
  reload: (): void => location.reload(),
}

let startPid: number | null = null
let pidBefore: Promise<number | null> | null = null
let timer: ReturnType<typeof setTimeout> | undefined
let generation = 0

const TOLD_KEY = 'alweice-hub-update-told'

function tellUpdated({ from, to }: { from: string | null; to: string }): void {
  const told = `${from ?? ''}>${to}`
  if (localStorage.getItem(TOLD_KEY) === told) return
  localStorage.setItem(TOLD_KEY, told)
  showToast(texts.localUpdatedToast(to))
}

const askPid = (): Promise<number | null> =>
  getHubInfo({ quiet: true }).then(
    ({ pid }) => pid,
    () => null,
  )

export function tellUpdatedOnLoad(update: UpdateResult | null): void {
  const isStillCompared = pidBefore !== null
  if (update?.status === 'done' && !isStillCompared) tellUpdated(update)
}

function tellResult(update: UpdateResult | null): void {
  if (update?.status === 'done') {
    tellUpdated(update)
    return
  }
  const result = resultText(machinesState, null, update)
  if (result) showToast(result.detail ? `${result.label}\n${result.detail}` : result.label)
}

async function reloadOrTell(asked: Promise<number | null>, update: UpdateResult | null) {
  const before = await asked
  const now = await askPid()
  if (localUpdateState.waiting) return
  const canCompare = before !== null && now !== null
  const isNewCore = canCompare ? now !== before : update?.status === 'done'
  if (isNewCore) page.reload()
  else if (update?.status !== 'canceled') tellResult(update)
}

export function followLocalUpdate(): void {
  watch(
    () => [machinesState.local !== null, updateOf(machinesState, 'local')] as const,
    ([isKnown, update]) => {
      if (!isKnown) return
      if (!isUnderway(update)) {
        const asked = pidBefore
        pidBefore = null
        if (asked !== null && !localUpdateState.waiting) void reloadOrTell(asked, update)
        return
      }
      pidBefore ??= askPid()
      if (isInstalling(update)) void coverUntilUpdated(pidBefore)
    },
    { immediate: true },
  )
}

async function coverUntilUpdated(asked: Promise<number | null>): Promise<void> {
  if (localUpdateState.waiting) return
  const mine = ++generation
  // Two modal dialogs at once do not keep focus and inertness reliably.
  closeDialog()
  await nextTick()
  if (mine !== generation) return
  setQuietAll(true)
  localUpdateState.waiting = true
  const pid = (await asked) ?? (await askPid())
  if (mine !== generation) return
  startPid = pid
  pollLater(mine)
}

function pollLater(mine: number) {
  timer = setTimeout(() => void poll(mine), POLL_MS)
}

async function poll(mine: number) {
  try {
    const { pid } = await getHubInfo({ quiet: true })
    if (mine !== generation) return
    if (pid !== startPid) {
      page.reload()
      return
    }
    const list = await listMachines()
    if (mine !== generation) return
    setUpdateInfo(list)
    const update = list.local?.update ?? null
    if (update?.status !== 'running') {
      stopWaiting()
      tellResult(update)
      return
    }
  } catch (e) {
    if (mine !== generation) return
    if (e instanceof ApiError && e.status === 423) {
      page.reload()
      return
    }
    if (!session.signedIn) {
      stopWaiting()
      return
    }
  }
  pollLater(mine)
}

export function stopWaiting(): void {
  pidBefore = null
  generation++
  clearTimeout(timer)
  timer = undefined
  setQuietAll(false)
  localUpdateState.waiting = false
}
