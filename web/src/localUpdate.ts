// Waiting while this computer's Hub updates (PRD-35). The update stops the core that took it and
// a new one starts, so every request may fail meanwhile: they are all quiet, and the page waits
// over the app instead of showing "Can't reach". Every 2 seconds it asks the core for its process
// id: another one is the new core, and the page loads again (the new web app with it). The same
// one with the update no longer running did not restart (already up to date, or failed): the wait
// ends there, saying how it went.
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
// Bumped when a wait ends: a poll of an earlier one that comes back late is dropped.
let generation = 0

/** Waits for this computer's Hub, whose core ran as `pid` when the update began. */
export async function waitForLocalUpdate(pid: number): Promise<void> {
  if (localUpdateState.waiting) return
  // The machines dialog is a modal too: two at once do not keep focus and inertness reliably.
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
    // A core that starts locks every browser (PRD-27), so the new one answers 423, not its
    // process id; loading again shows the lock screen, and the update's result after unlocking.
    if (e instanceof ApiError && e.status === 423) {
      page.reload()
      return
    }
    // Signed out meanwhile: the sign-in page is shown, not this wait.
    if (!session.signedIn) {
      stopWaiting()
      return
    }
    // Otherwise the core is restarting.
  }
  pollLater(mine)
}

/** Also what a test starts from. */
export function stopWaiting(): void {
  generation++
  clearTimeout(timer)
  timer = undefined
  setQuietAll(false)
  localUpdateState.waiting = false
}
