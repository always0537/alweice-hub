import { ApiError, importSession, resumeSession, type MachineId, type Session } from './api'
import { peekConversation } from './conversations'
import { clearDraft } from './draft'
import { resumeState, startResume } from './resume'
import { addSession, reloadSessions, sessionsOf } from './sessions'
import { openSession, replaceSessionTab } from './workspace/tabs'

export interface EarlierRow {
  id: string
  title: string
  time: string
  inSidebar: boolean
}

export interface EarlierStatus {
  text: string
  error: boolean
}

export interface EarlierList {
  rows: EarlierRow[]
  status: EarlierStatus | null
  busy: boolean
}

export function listedAs(m: MachineId, agentId: string, agentSessionId: string): Session | null {
  const same = (s: Session) => s.agentId === agentId && s.agentSessionId === agentSessionId
  return sessionsOf(m).sessions?.find(same) ?? null
}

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

export async function openEarlier(
  m: MachineId,
  current: Session,
  pickedAgentSessionId: string,
  clearInput: () => void,
): Promise<void> {
  const picked = await listed(m, current, pickedAgentSessionId)
  const replaces = isEmpty(m, current.id) ? current.id : undefined

  clearDraft(`${m}/${current.id}`)
  clearInput()

  if (picked.state === 'ended' && !resumeState(m, picked.id).resuming) {
    void startResume(m, picked.id, { replaces })
  } else if (replaces !== undefined) {
    resumeSession(picked.id, m, replaces).catch(() => {})
  }

  if (replaces === undefined) openSession(m, picked.id)
  else await replaceSessionTab(m, replaces, picked.id)
}
