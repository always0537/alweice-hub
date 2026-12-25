// Restarting a conversation so that its agent runs with the plugins set for its project now
// (PRD-54): it is ended, and resumed once it has ended. One nothing was said in cannot be resumed
// (the agents keep no record of it), so a new one of the same agent and folder takes its place, and
// only then does it go.
//
// Kept by machine and conversation, not by the dialog it is started from: one closed meanwhile must
// not leave the conversation ended. In memory only, and forgotten on signing out. Locking does not
// stop it: the lists are empty until the page is unlocked, and it goes on from there.
import { reactive, watch } from 'vue'
import {
  ApiError,
  createSession,
  deleteSession,
  endSession,
  type MachineId,
  type Session,
} from './api'
import { peekConversation } from './conversations'
import { moveDraft } from './draft'
import { isEmpty } from './earlier'
import { movePictures } from './pendingPictures'
import { resumeFailure, startResume } from './resume'
import { addSession, removeSessions, sessionsOf } from './sessions'
import { texts } from './texts'
import { closeDialog, ui } from './ui'
import { replaceSessionTab } from './workspace/tabs'

export interface RestartState {
  restarting: boolean
  /** Why the last try failed, as shown; empty when it did not. */
  error: string
}

/** Why a conversation cannot be restarted now, the first reason that holds. */
export type RestartBlock =
  /** What is in it is not known yet. */
  | 'loading'
  | 'question'
  | 'working'
  | 'queued'
  | 'background'
  /** Nothing was said in it, but it has a name or a pin, which a new one would not have. */
  | 'unsaid'

interface Kept {
  state: RestartState
  /** Stops waiting for the conversation to run again, while there is an error that would clear. */
  unwatch: (() => void) | null
}

const all = new Map<string, Kept>()
/** What still waits for a conversation to end. */
const waiting = new Set<() => void>()
// Bumped on signing out: what is under way then changes nothing any more.
let generation = 0

function keptOf(m: MachineId, id: string): Kept {
  const key = `${m}/${id}`
  let kept = all.get(key)
  if (!kept) {
    kept = { state: reactive({ restarting: false, error: '' }), unwatch: null }
    all.set(key, kept)
  }
  return kept
}

/** Whether conversation `id` of `m` is being restarted, and why it last failed. Reactive. */
export function restartState(m: MachineId, id: string): Readonly<RestartState> {
  return keptOf(m, id).state
}

const find = (m: MachineId, id: string): Session | null =>
  sessionsOf(m).sessions?.find((s) => s.id === id) ?? null
const isLive = (m: MachineId, id: string) => {
  const s = find(m, id)
  return s !== null && s.state !== 'ended'
}

/**
 * Whether it can go without a loss. Not one a message was sent in, whatever it shows: an agent that
 * cannot read its record resumes it with nothing in it.
 */
const isUnsaid = (m: MachineId, id: string) =>
  isEmpty(m, id) && find(m, id)?.lastSentAt === null

/** Why the running conversation `id` cannot be restarted now; `null` when it can. Reactive. */
export function restartBlock(m: MachineId, id: string): RestartBlock | null {
  const s = find(m, id)
  const view = peekConversation(id, m)?.view
  if (!s || !view || view.unavailable) return 'loading'
  // The turn goes on while the agent waits for an answer.
  if (s.state === 'waiting' || view.pending.length > 0) return 'question'
  const isCompacting = view.items.some((i) => i.type === 'compaction' && i.state === 'pending')
  if (s.turnRunning || view.turnRunning || isCompacting) return 'working'
  if (view.queued.length > 0) return 'queued'
  if ((s.background ?? []).length > 0) return 'background'
  if (view.items.length === 0 && s.lastSentAt === null && !isEmpty(m, id)) return 'unsaid'
  return null
}

const reasonOf = (e: unknown) => (e instanceof ApiError ? e.message : texts.unreachable)

/**
 * Restarts conversation `id` of machine `m`, or only resumes it when it has ended already, as after
 * a restart that failed half way. Settles once that is over; never rejects.
 */
export async function restartSession(m: MachineId, id: string): Promise<void> {
  const kept = keptOf(m, id)
  const s = find(m, id)
  if (kept.state.restarting || !s) return
  const isEnded = s.state === 'ended'
  if (!isEnded && restartBlock(m, id) !== null) return
  const mine = generation
  clearError(kept)
  kept.state.restarting = true
  const steps = isEnded ? resume(m, id) : isUnsaid(m, id) ? replace(m, s) : endThenResume(m, id)
  const why = await steps
  if (mine !== generation) return
  kept.state.restarting = false
  if (why !== '') setError(kept, m, id, texts.couldntRestart(why))
}

/** The steps say why they failed: `''` when they did not, or when there is nothing to say. */
type Step = Promise<string>

async function resume(m: MachineId, id: string): Step {
  return (await startResume(m, id)) ? '' : resumeFailure(m, id)
}

async function endThenResume(m: MachineId, id: string): Step {
  try {
    await endSession(id, m)
  } catch (e) {
    if (!(e instanceof ApiError) || e.status !== 404) return reasonOf(e)
    removeSessions([id], m)
    return ''
  }
  return new Promise((resolve) => {
    let stop: (() => void) | null = null
    const done = (step: string | Step) => {
      stop?.()
      waiting.delete(giveUp)
      resolve(step)
    }
    const giveUp = () => done('')
    waiting.add(giveUp)
    const look = () => {
      if (sessionsOf(m).sessions === null) return
      const s = find(m, id)
      if (s === null) giveUp()
      // At once, so that nothing sees it ended and not being resumed.
      else if (s.state === 'ended') done(resume(m, id))
    }
    stop = watch(() => [sessionsOf(m).sessions, find(m, id)?.state], look, { flush: 'sync' })
    look()
  })
}

/** Puts a new conversation in the place of `s`, in which nothing was said. */
async function replace(m: MachineId, s: Session): Step {
  const mine = generation
  let added: Session
  try {
    added = await createSession(s.agentId, s.cwd, '', m)
  } catch (e) {
    return reasonOf(e)
  }
  if (mine !== generation) return ''
  // Something was said in it, or it was given a name, meanwhile: it stays.
  const isKept = () => find(m, s.id) !== null && !isUnsaid(m, s.id)
  if (isKept()) {
    deleteSession(added.id, m).catch(() => {})
    return ''
  }
  addSession(added, m)
  moveDraft(`${m}/${s.id}`, `${m}/${added.id}`)
  movePictures(`${m}/${s.id}`, `${m}/${added.id}`)
  await replaceSessionTab(m, s.id, added.id)
  if (mine !== generation) return ''
  const isShown = ui.dialog === 'projectPlugins' && ui.machine === m && ui.session === s.id
  if (!isKept()) {
    // Failing, the old one just stays on the list.
    deleteSession(s.id, m).then(
      () => removeSessions([s.id], m),
      () => {},
    )
  }
  ui.inputFocus = `${m}/${added.id}`
  if (isShown) closeDialog()
  return ''
}

function setError(kept: Kept, m: MachineId, id: string, error: string) {
  kept.state.error = error
  // Resumed elsewhere: the reason must not come back when it ends again. Sync: it may run and end
  // before a batched watcher looks.
  kept.unwatch = watch(
    () => isLive(m, id),
    (now) => {
      if (now) clearError(kept)
    },
    { flush: 'sync' },
  )
}

function clearError(kept: Kept) {
  kept.state.error = ''
  kept.unwatch?.()
  kept.unwatch = null
}

/** On signing out: forgets every restart; what is still to come of one changes nothing. */
export function resetRestarts(): void {
  generation++
  for (const giveUp of [...waiting]) giveUp()
  for (const kept of all.values()) {
    clearError(kept)
    kept.state.restarting = false
  }
}
