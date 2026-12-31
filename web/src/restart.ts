// The agents keep no record of a conversation nothing was said in: it cannot be resumed.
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
  error: string
  note: string
  noteBelow: string
}

interface Settings {
  mode: Choice | null
  model: Choice | null
  effort: Choice | null
}

export type RestartBlock =
  | 'loading'
  | 'question'
  | 'working'
  | 'queued'
  | 'background'
  | 'unsaid'

interface Kept {
  state: RestartState
  settings: Settings | null
  unwatch: (() => void) | null
}

const all = new Map<string, Kept>()
const waiting = new Set<() => void>()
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

export function restartState(m: MachineId, id: string): Readonly<RestartState> {
  return keptOf(m, id).state
}

export function clearNote(m: MachineId, id: string): void {
  keptOf(m, id).state.note = ''
}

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

/** `lastSentAt` too: an agent that cannot read its record resumes it with nothing in it. */
const isUnsaid = (m: MachineId, id: string, view = peekConversation(id, m)?.view) =>
  isEmpty(m, id, view) && find(m, id)?.lastSentAt === null

export function restartBlock(m: MachineId, id: string): RestartBlock | null {
  const s = find(m, id)
  const view = peekConversation(id, m)?.view
  if (!s || !view || view.unavailable) return 'loading'
  if (s.state === 'waiting' || view.pending.length > 0) return 'question'
  const isCompacting = view.items.some((i) => i.type === 'compaction' && i.state === 'pending')
  if (s.returning || s.turnRunning || view.turnRunning || isCompacting) return 'working'
  if (view.queued.length > 0) return 'queued'
  if ((s.background ?? []).length > 0) return 'background'
  if (view.items.length === 0 && s.lastSentAt === null && !isEmpty(m, id)) return 'unsaid'
  return null
}

const reasonOf = (e: unknown) => (e instanceof ApiError ? e.message : texts.unreachable)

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

const isReady = (m: MachineId) =>
  !lockState.locked &&
  (sessionsOf(m).sessions !== null ||
    (m !== 'local' && machinesState.loaded && machineOf(m) === null))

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

type Step = Promise<string>

async function resume(m: MachineId, id: string): Step {
  const mine = generation
  while (!(await startResume(m, id, { staysInPlace: true }))) {
    if (mine !== generation) return ''
    if (isReady(m)) {
      if (resumeUnanswered(m, id) && isLive(m, id)) break
      return resumeFailure(m, id)
    }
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

async function setAgain(m: MachineId, id: string, settings: Settings | null): Promise<void> {
  if (!settings?.mode && !settings?.model && !settings?.effort) return
  const mine = generation
  await until(() => isReady(m))
  if (mine !== generation) return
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
  if (settings.effort && settings.model && settings.model.id !== now?.model) {
    now = await readNow()
  }
  if (now) {
    await again(settings.effort, now.effort, now.efforts, setEffort, texts.couldntKeepEffort)
  } else if (settings.effort) {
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
      else if (s.state === 'ended') done(resume(m, id))
    }
    stop = watch(() => [sessionsOf(m).sessions, find(m, id)?.state], look, { flush: 'sync' })
    look()
  })
}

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
  const read = () => getItems(s.id, { quiet: true }, m)
  const view = peekConversation(s.id, m)?.view ?? (await askUnlocked(m, read).catch(() => null))
  await until(() => isReady(m))
  if (mine !== generation) return ''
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
    await until(() => isReady(m))
    if (mine === generation) await swap()
  }
  if (mine !== generation) return ''
  const isShown = isDialogOf(m, s.id)
  if (!isKept()) {
    deleteSession(s.id, m).then(
      () => removeSessions([s.id], m),
      () => {},
    )
  }
  const at = activeTab.value
  const isCurrent = at?.kind === 'session' && at.machine === m && at.id === added.id
  if (isCurrent) ui.inputFocus = `${m}/${added.id}`
  if (isShown) closeDialog()
  return ''
}

function setError(kept: Kept, m: MachineId, id: string, error: string) {
  kept.state.error = error
  const mayRun = !isLive(m, id) && resumeUnanswered(m, id)
  // Sync: it may run and end before a batched watcher looks.
  kept.unwatch = watch(
    () => isLive(m, id),
    (now) => {
      if (!now) return
      clearError(kept)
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

export function resetRestarts(): void {
  generation++
  for (const giveUp of [...waiting]) giveUp()
  for (const kept of all.values()) {
    clearError(kept)
    kept.settings = null
    Object.assign(kept.state, { restarting: false, note: '', noteBelow: '' })
  }
}
