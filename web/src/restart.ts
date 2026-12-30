// Restarting a conversation so that its agent runs with the plugins set for its project now
// (PRD-54): it is ended, and resumed once it has ended. One nothing was said in cannot be resumed
// (the agents keep no record of it), so a new one of the same agent and folder takes its place, and
// only then does it go.
//
// An agent always starts in its own first mode, model and effort, so those the conversation had are
// set again after: whoever chose to only plan must not find files changed.
//
// Kept by machine and conversation, not by the dialog it is started from: one closed meanwhile must
// not leave the conversation ended. In memory only, and forgotten on signing out. Locking does not
// stop it: the core refuses everything and the lists are empty until the page is unlocked, so it
// waits for that (`isReady`) and goes on from there. A phone locks each time the page goes to the
// background.
import { reactive, watch } from 'vue'
import {
  ApiError,
  createSession,
  type Choice,
  deleteSession,
  endSession,
  getItems,
  type ItemsView,
  type MachineId,
  type Session,
  setEffort,
  setMode,
  setModel,
} from './api'
import { peekConversation } from './conversations'
import { moveDraft } from './draft'
import { isEmpty } from './earlier'
import { lockState } from './lock'
import { machineOf, machinesState } from './machines'
import { moveFiles } from './pendingFiles'
import { movePictures } from './pendingPictures'
import { resumeFailure, resumeUnanswered, startResume } from './resume'
import { addSession, loadOwners, removeSessions, sessionsOf } from './sessions'
import { texts } from './texts'
import { closeDialog, ui } from './ui'
import { activeTab, replaceSessionTab } from './workspace/tabs'

export interface RestartState {
  restarting: boolean
  /** Why the last try failed, as shown; empty when it did not. */
  error: string
  /**
   * What could not be set again, though it runs: said in the dialog until that is closed, or, when
   * it is closed already, under the conversation's field (`takeNoteBelow`). Empty when nothing.
   */
  note: string
  noteBelow: string
}

/** The mode, model and effort a conversation had, with the names they were shown by. */
interface Settings {
  mode: Choice | null
  model: Choice | null
  effort: Choice | null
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
  /** What to set again; kept while a restart failed half way, for the next try. */
  settings: Settings | null
  /** Stops waiting for the conversation to run again, while there is an error that would clear. */
  unwatch: (() => void) | null
}

const all = new Map<string, Kept>()
/** What still waits: for a conversation to end, or for the page to be unlocked. */
const waiting = new Set<() => void>()
// Bumped on signing out: what is under way then changes nothing any more.
let generation = 0

function keptOf(m: MachineId, id: string): Kept {
  const key = `${m}/${id}`
  let kept = all.get(key)
  if (!kept) {
    const state = reactive({ restarting: false, error: '', note: '', noteBelow: '' })
    kept = { state, settings: null, unwatch: null }
    all.set(key, kept)
  }
  return kept
}

/** Whether conversation `id` of `m` is being restarted, and why it last failed. Reactive. */
export function restartState(m: MachineId, id: string): Readonly<RestartState> {
  return keptOf(m, id).state
}

/** The dialog that shows `note` is closed. */
export function clearNote(m: MachineId, id: string): void {
  keptOf(m, id).state.note = ''
}

/** What to say under the conversation's field, once. */
export function takeNoteBelow(m: MachineId, id: string): string {
  const { state } = keptOf(m, id)
  const note = state.noteBelow
  state.noteBelow = ''
  return note
}

const isDialogOf = (m: MachineId, id: string) =>
  ui.dialog === 'projectPlugins' && ui.machine === m && ui.session === id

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
const isUnsaid = (m: MachineId, id: string, view = peekConversation(id, m)?.view) =>
  isEmpty(m, id, view) && find(m, id)?.lastSentAt === null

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
  kept.state.note = ''
  kept.state.noteBelow = ''
  if (!isEnded) kept.settings = settingsOf(peekConversation(id, m)?.view ?? null)
  kept.state.restarting = true
  const steps = isEnded ? resume(m, id) : isUnsaid(m, id) ? replace(m, s) : endThenResume(m, id)
  const why = await steps
  if (mine !== generation) return
  kept.state.restarting = false
  if (why !== '') setError(kept, m, id, texts.couldntRestart(why))
}

/** Not locked, and machine `m`'s list is there (or the machine is gone). */
const isReady = (m: MachineId) =>
  !lockState.locked &&
  (sessionsOf(m).sessions !== null ||
    (m !== 'local' && machinesState.loaded && machineOf(m) === null))

/** Resolves once `isDone`, or on signing out. */
function until(isDone: () => boolean): Promise<void> {
  if (isDone()) return Promise.resolve()
  return new Promise((resolve) => {
    const done = () => {
      stop()
      waiting.delete(done)
      resolve()
    }
    const stop = watch(isDone, (now) => now && done(), { flush: 'sync' })
    waiting.add(done)
  })
}

/** Asks what can be asked twice: again once unlocked, when it failed as the page was locked. */
async function askUnlocked<T>(m: MachineId, ask: () => Promise<T>): Promise<T> {
  const mine = generation
  for (;;) {
    try {
      return await ask()
    } catch (e) {
      if (!lockState.locked) throw e
      await until(() => isReady(m))
      if (mine !== generation) throw e
    }
  }
}

/** The steps say why they failed: `''` when they did not, or when there is nothing to say. */
type Step = Promise<string>

async function resume(m: MachineId, id: string): Step {
  const mine = generation
  while (!(await startResume(m, id))) {
    if (mine !== generation) return ''
    if (isReady(m)) {
      // Only the answer was lost: the list has it running.
      if (resumeUnanswered(m, id) && isLive(m, id)) break
      return resumeFailure(m, id)
    }
    // Locked meanwhile, which forgets the resume here and not in the core: asked again, that gives
    // the conversation as it runs.
    await until(() => isReady(m))
    if (mine !== generation || find(m, id) === null) return ''
  }
  const kept = keptOf(m, id)
  const settings = kept.settings
  kept.settings = null
  await setAgain(m, id, settings)
  return ''
}

function settingsOf(view: ItemsView | null): Settings {
  const named = (id: string | null | undefined, list: Choice[] | null | undefined) =>
    id ? (list?.find((c) => c.id === id) ?? { id, name: id }) : null
  return {
    mode: named(view?.mode, view?.modes),
    model: named(view?.model, view?.models),
    effort: named(view?.effort, view?.efforts),
  }
}

/**
 * Gives conversation `id`, just started, the `settings` it does not have, the mode first and the
 * effort, which goes by the model, last. What cannot be set is said, and is no failure of the
 * restart: it runs.
 */
async function setAgain(m: MachineId, id: string, settings: Settings | null): Promise<void> {
  if (!settings?.mode && !settings?.model && !settings?.effort) return
  const mine = generation
  await until(() => isReady(m))
  if (mine !== generation) return
  // Not the cache's: that may still be from before. Without it the mode and the model are set, needed or not.
  const read = () => getItems(id, { quiet: true }, m)
  let unread = ''
  const readNow = () =>
    askUnlocked(m, read).catch((e: unknown) => {
      unread = reasonOf(e)
      return null
    })
  let now = await readNow()
  const notes: string[] = []
  const again = async (
    wanted: Choice | null,
    current: string | null | undefined,
    offered: Choice[] | null | undefined,
    set: typeof setMode,
    say: (name: string, why: string) => string,
  ) => {
    if (mine !== generation || !wanted || wanted.id === current) return
    if (now && !offered?.some((c) => c.id === wanted.id)) {
      notes.push(say(wanted.name, texts.notOfferedNow))
      return
    }
    try {
      await askUnlocked(m, () => set(id, wanted.id, m))
    } catch (e) {
      notes.push(say(wanted.name, reasonOf(e)))
    }
  }
  await again(settings.mode, now?.mode, now?.modes, setMode, texts.couldntKeepMode)
  await again(settings.model, now?.model, now?.models, setModel, texts.couldntKeepModel)
  if (mine !== generation) return
  // Another model has other efforts, and may have changed the one in use.
  if (settings.effort && settings.model && settings.model.id !== now?.model) {
    now = await readNow()
  }
  if (now) {
    await again(settings.effort, now.effort, now.efforts, setEffort, texts.couldntKeepEffort)
  } else if (settings.effort) {
    // The user may never have picked it, so it is not sent without knowing that it changed.
    notes.push(texts.couldntKeepEffort(settings.effort.name, unread))
  }
  if (mine !== generation) return
  keptOf(m, id).state[isDialogOf(m, id) ? 'note' : 'noteBelow'] = notes.join('\n')
}

async function endThenResume(m: MachineId, id: string): Step {
  try {
    await askUnlocked(m, () => endSession(id, m))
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
  await setAgain(m, added.id, keptOf(m, s.id).settings)
  if (mine !== generation) return ''
  await loadOwners()
  await until(() => isReady(m))
  // Locking empties the cache too.
  const read = () => getItems(s.id, { quiet: true }, m)
  const view = peekConversation(s.id, m)?.view ?? (await askUnlocked(m, read).catch(() => null))
  await until(() => isReady(m))
  if (mine !== generation) return ''
  // Something was said in it, or it was given a name, meanwhile: it stays.
  const isKept = () =>
    find(m, s.id) !== null && !isUnsaid(m, s.id, peekConversation(s.id, m)?.view ?? view)
  if (isKept()) {
    deleteSession(added.id, m).catch(() => {})
    return ''
  }
  addSession(added, m)
  moveDraft(`${m}/${s.id}`, `${m}/${added.id}`)
  movePictures(`${m}/${s.id}`, `${m}/${added.id}`)
  moveFiles(`${m}/${s.id}`, `${m}/${added.id}`)
  const swap = () => replaceSessionTab(m, s.id, added.id, { onlyInPlace: true })
  await swap()
  if (!isReady(m)) {
    // Locked while other windows were asked for the tab: nothing was replaced.
    await until(() => isReady(m))
    if (mine === generation) await swap()
  }
  if (mine !== generation) return ''
  const isShown = isDialogOf(m, s.id)
  if (!isKept()) {
    // Failing, the old one just stays on the list.
    deleteSession(s.id, m).then(
      () => removeSessions([s.id], m),
      () => {},
    )
  }
  const at = activeTab.value
  // The user may have gone to another tab, and type there.
  const isCurrent = at?.kind === 'session' && at.machine === m && at.id === added.id
  if (isCurrent) ui.inputFocus = `${m}/${added.id}`
  if (isShown) closeDialog()
  return ''
}

function setError(kept: Kept, m: MachineId, id: string, error: string) {
  kept.state.error = error
  // Now: locking forgets it, and a phone that lost its connection locks soon after.
  const mayRun = !isLive(m, id) && resumeUnanswered(m, id)
  // Resumed elsewhere: the reason must not come back when it ends again. Sync: it may run and end
  // before a batched watcher looks.
  kept.unwatch = watch(
    () => isLive(m, id),
    (now) => {
      if (!now) return
      clearError(kept)
      // Resumed by this restart after all, whose answer was lost. Else its settings are as whoever
      // resumed it wants them.
      if (mayRun) void setAgainLate(kept, m, id)
      kept.settings = null
    },
    { flush: 'sync' },
  )
}

async function setAgainLate(kept: Kept, m: MachineId, id: string) {
  const mine = generation
  kept.state.restarting = true
  await setAgain(m, id, kept.settings)
  if (mine === generation) kept.state.restarting = false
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
    kept.settings = null
    Object.assign(kept.state, { restarting: false, note: '', noteBelow: '' })
  }
}
