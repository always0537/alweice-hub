import { reactive, watch } from 'vue'
import { ApiError, resumeSession, type MachineId } from './api'
import { removeSessions, replaceStarted, sessionsOf } from './sessions'
import { isTeamRunElsewhere, takeWholeTeam, whyNotTaken } from './takeOver'
import { texts } from './texts'

export interface ResumeState {
  resuming: boolean
  error: string
}

interface Going {
  promise: Promise<boolean>
  settle: (ok: boolean) => void
}

interface Kept {
  state: ResumeState
  reason: string
  isUnanswered: boolean
  going: Going | null
  unwatch: (() => void) | null
}

const all = new Map<string, Kept>()
const endListeners = new Set<() => void>()

export function onResumeEnd(fn: () => void): () => void {
  endListeners.add(fn)
  return () => endListeners.delete(fn)
}

function keptOf(m: MachineId, id: string): Kept {
  const key = `${m}/${id}`
  let kept = all.get(key)
  if (!kept) {
    const state = reactive({ resuming: false, error: '' })
    kept = { state, reason: '', isUnanswered: false, going: null, unwatch: null }
    all.set(key, kept)
  }
  return kept
}

export function resumeState(m: MachineId, id: string): Readonly<ResumeState> {
  return keptOf(m, id).state
}

export function resumeFailure(m: MachineId, id: string): string {
  return keptOf(m, id).reason
}

export function resumeUnanswered(m: MachineId, id: string): boolean {
  return keptOf(m, id).isUnanswered
}

async function resumeWithTeam(m: MachineId, id: string, replaces?: string): Promise<void> {
  const failure = await takeWholeTeam({ machine: m, id }, { resumes: true })
  if (failure !== null) throw new ApiError(409, 'NOT_RESUMED', failure.message)
  if (replaces !== undefined) resumeSession(id, m, replaces).catch(() => {})
}

export function startResume(
  m: MachineId,
  id: string,
  { replaces, staysInPlace = false }: { replaces?: string; staysInPlace?: boolean } = {},
): Promise<boolean> {
  const kept = keptOf(m, id)
  if (kept.going) return kept.going.promise
  let settle!: (ok: boolean) => void
  const promise = new Promise<boolean>((resolve) => (settle = resolve))
  const going: Going = { promise, settle }
  clearError(kept)
  kept.reason = ''
  kept.isUnanswered = false
  kept.going = going
  kept.state.resuming = true
  const resumed =
    !staysInPlace && isTeamRunElsewhere({ machine: m, id })
      ? resumeWithTeam(m, id, replaces)
      : replaceStarted(id, m, () => resumeSession(id, m, replaces))
  resumed.then(
    () => {
      if (kept.going === going) end(kept, true)
    },
    (e: unknown) => {
      if (kept.going !== going) return
      kept.isUnanswered = !(e instanceof ApiError) || e.code === 'MACHINE_UNREACHABLE'
      if (e instanceof ApiError) {
        if (e.status === 404) removeSessions([id], m)
        else {
          kept.reason = e.message
          setError(kept, m, id, whyNotTaken(e, texts.couldntResume))
        }
      } else kept.reason = texts.unreachable
      end(kept, false)
    },
  )
  return promise
}

function end(kept: Kept, ok: boolean) {
  const going = kept.going
  kept.going = null
  kept.state.resuming = false
  if (!going) return
  going.settle(ok)
  for (const fn of endListeners) fn()
}

function setError(kept: Kept, m: MachineId, id: string, error: string) {
  const live = () => {
    const state = sessionsOf(m).sessions?.find((s) => s.id === id)?.state
    return state !== undefined && state !== 'ended'
  }
  // Sync: it may run and end again before a batched watcher looks.
  if (live()) return
  kept.state.error = error
  kept.unwatch = watch(live, () => clearError(kept), { flush: 'sync' })
}

function clearError(kept: Kept) {
  kept.state.error = ''
  kept.unwatch?.()
  kept.unwatch = null
}

export function resetResumes(): void {
  for (const kept of all.values()) {
    clearError(kept)
    kept.reason = ''
    kept.isUnanswered = false
    end(kept, false)
  }
}
