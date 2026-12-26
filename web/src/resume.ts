// Resuming ended conversations: which ones the core is starting again now, and why the last try
// of each failed. Kept by machine and conversation, not by the window that shows one, so it
// outlives switching tabs and a resume can start before its conversation is shown. In memory
// only, and forgotten on signing out.
//
// `conversations.ts` looks here before it reads a conversation, so nothing here may import it:
// reading the content again once resumed is up to the cache and the conversation window.

import { reactive, watch } from 'vue'
import { ApiError, resumeSession, type MachineId } from './api'
import { removeSessions, replaceStarted, sessionsOf } from './sessions'
import { texts } from './texts'

export interface ResumeState {
  /** The core was asked to resume it and has not answered yet. */
  resuming: boolean
  /** Why the last try failed, as shown; empty when it did not. */
  error: string
}

/** A resume the core has not answered yet. */
interface Going {
  promise: Promise<boolean>
  settle: (ok: boolean) => void
}

interface Kept {
  state: ResumeState
  /** Why the last try failed, in the words it came in; empty when it did not. */
  reason: string
  /** The last try failed without the core's answer: it may have resumed it all the same. */
  isUnanswered: boolean
  going: Going | null
  /** Stops waiting for the conversation to run, while there is an error that would clear. */
  unwatch: (() => void) | null
}

const all = new Map<string, Kept>()
const endListeners = new Set<() => void>()

/** Calls `fn` each time a resume ended, either way. Returns the way to stop. */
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

/** Whether conversation `id` of machine `m` is being resumed, and why it last failed. Reactive. */
export function resumeState(m: MachineId, id: string): Readonly<ResumeState> {
  return keptOf(m, id).state
}

/**
 * Why the last try to resume it failed, without "Couldn't resume", for whoever says it in a
 * sentence of their own; also when the core could not be reached. Empty when it did not fail, or
 * the conversation was gone.
 */
export function resumeFailure(m: MachineId, id: string): string {
  return keptOf(m, id).reason
}

/** Whether that try got no answer: the core may have resumed it all the same. */
export function resumeUnanswered(m: MachineId, id: string): boolean {
  return keptOf(m, id).isUnanswered
}

/**
 * Starts the conversation's agent again; asked again meanwhile, gives the same promise. Resolves
 * `true` once it runs, `false` if it does not (`error` says why, unless the app shows that
 * itself) or the user signed out first. Never rejects. `replaces`: the empty conversation this
 * one takes the place of, which the core then removes.
 */
export function startResume(
  m: MachineId,
  id: string,
  { replaces }: { replaces?: string } = {},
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
  resumeSession(id, m, replaces).then(
    async (resumed) => {
      // Signed out since: the list this would change is another sign-in's.
      if (kept.going !== going) return
      await replaceStarted(resumed, m)
      if (kept.going === going) end(kept, true)
    },
    (e: unknown) => {
      if (kept.going !== going) return
      kept.isUnanswered = !(e instanceof ApiError) || e.code === 'MACHINE_UNREACHABLE'
      // Anything but an answer of the core is shown by the app as a whole ("Can't reach").
      if (e instanceof ApiError) {
        if (e.status === 404) removeSessions([id], m)
        else {
          kept.reason = e.message
          setError(kept, m, id, texts.couldntResume(e.message))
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
  // Once it runs after all (resumed in another window), the reason must not come back when it
  // ends. Sync: it may run and end again before a batched watcher looks.
  if (live()) return
  kept.state.error = error
  kept.unwatch = watch(live, () => clearError(kept), { flush: 'sync' })
}

function clearError(kept: Kept) {
  kept.state.error = ''
  kept.unwatch?.()
  kept.unwatch = null
}

/** On signing out: forgets every state; an answer still to come changes nothing. */
export function resetResumes(): void {
  for (const kept of all.values()) {
    clearError(kept)
    kept.reason = ''
    kept.isUnanswered = false
    end(kept, false)
  }
  // The states stay, blank: a window still there goes on looking at the same ones.
}
