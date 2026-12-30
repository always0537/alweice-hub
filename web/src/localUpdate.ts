import { nextTick, reactive } from 'vue'
import { ApiError, getHubInfo, listMachines, setQuietAll } from './api'
import { machinesState, setUpdateInfo } from './machines'
import { session } from './session'
import { showToast } from './toast'
import { closeDialog } from './ui'
import { resultText } from './update'

export const POLL_MS = 2000

export const localUpdateState = reactive({ waiting: false })

/** Loading the page again; a test replaces it (jsdom cannot). */
export const page = {
  reload: (): void => location.reload(),
}

let startPid = 0
let timer: ReturnType<typeof setTimeout> | undefined
let generation = 0

export async function waitForLocalUpdate(pid: number): Promise<void> {
  if (localUpdateState.waiting) return
  // Two modal dialogs at once do not keep focus and inertness reliably.
  closeDialog()
  await nextTick()
  startPid = pid
  setQuietAll(true)
  localUpdateState.waiting = true
  pollLater(++generation)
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
      const result = resultText(machinesState, null, update)
      if (result) showToast(result.detail ? `${result.label}\n${result.detail}` : result.label)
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
  generation++
  clearTimeout(timer)
  timer = undefined
  setQuietAll(false)
  localUpdateState.waiting = false
}
