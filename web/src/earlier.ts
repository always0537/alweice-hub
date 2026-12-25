// Going back to an earlier conversation of the same agent and folder from the one shown
// (`/resume`, PRD-48): put on Hub's list when it is not there yet, resumed, and opened. An empty
// conversation gives way to it: its tab here at once, the conversation itself in the core, which
// removes it only once the other one runs, and decides by itself whether it is empty. So nothing
// is deleted from here, and when resuming fails both are still there.

import { ApiError, importSession, resumeSession, type MachineId, type Session } from './api'
import { peekConversation } from './conversations'
import { clearDraft } from './draft'
import { resumeState, startResume } from './resume'
import { addSession, reloadSessions, sessionsOf } from './sessions'
import { openSession, replaceSessionTab } from './workspace/tabs'

/** An earlier conversation as the list offers it. */
export interface EarlierRow {
  /** The agent's own id of it. */
  id: string
  title: string
  /** When it was last used; empty when that is not known. */
  time: string
  /** On Hub's list already. */
  inSidebar: boolean
}

export interface EarlierStatus {
  text: string
  error: boolean
}

/** What the open list shows: rows, or why there are none. */
export interface EarlierList {
  rows: EarlierRow[]
  status: EarlierStatus | null
  /** One is being opened: none can be picked. */
  busy: boolean
}

/** The conversation on machine `m`'s list that is agent `agentId`'s own `agentSessionId`. */
export function listedAs(m: MachineId, agentId: string, agentSessionId: string): Session | null {
  const same = (s: Session) => s.agentId === agentId && s.agentSessionId === agentSessionId
  return sessionsOf(m).sessions?.find(same) ?? null
}

/** The picked one as Hub's list has it, put there first when it is not. */
async function listed(m: MachineId, current: Session, picked: string): Promise<Session> {
  const { agentId, cwd, id } = current
  const known = listedAs(m, agentId, picked)
  if (known) return known
  try {
    const added = await importSession(agentId, picked, cwd, m, id)
    addSession(added, m)
    return added
  } catch (e) {
    if (!(e instanceof ApiError) || e.code !== 'ALREADY_ADDED') throw e
    await reloadSessions(m)
    const found = listedAs(m, agentId, picked)
    if (!found) throw e
    return found
  }
}

/** Whether nothing was ever done with it, as far as this window knows. */
export function isEmpty(
  m: MachineId,
  id: string,
  view = peekConversation(id, m)?.view,
): boolean {
  const s = sessionsOf(m).sessions?.find((x) => x.id === id)
  if (!s || !view || view.unavailable) return false
  return (
    s.title === '' &&
    s.pinnedAt === null &&
    view.items.length === 0 &&
    view.queued.length === 0 &&
    view.pending.length === 0
  )
}

/**
 * Opens the conversation `pickedAgentSessionId` of `current`'s agent and folder, resuming it unless
 * it runs. `clearInput` empties the field `/resume` was typed in. Settles once the tab is there,
 * not once it runs (`resumeState` says how that goes); rejects, with nothing changed, when it
 * cannot be put on Hub's list.
 */
export async function openEarlier(
  m: MachineId,
  current: Session,
  pickedAgentSessionId: string,
  clearInput: () => void,
): Promise<void> {
  const picked = await listed(m, current, pickedAgentSessionId)
  // Only now: a message may have been sent while it was being added.
  const replaces = isEmpty(m, current.id) ? current.id : undefined

  // Before the tab changes: the window keeps what is in the field as a draft when it leaves.
  clearDraft(`${m}/${current.id}`)
  clearInput()

  if (picked.state === 'ended' && !resumeState(m, picked.id).resuming) {
    void startResume(m, picked.id, { replaces })
  } else if (replaces !== undefined) {
    // Runs already, or is about to: asked again only for the core to remove the empty one, which
    // `startResume` would not pass on. Failing, that one just stays on the list.
    resumeSession(picked.id, m, replaces).catch(() => {})
  }

  if (replaces === undefined) openSession(m, picked.id)
  else await replaceSessionTab(m, replaces, picked.id)
}
