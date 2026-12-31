import {
  ApiError,
  reasonOf,
  takeOver,
  takeOverTeam,
  TeamUnreachable,
  type SessionPlace,
  type TeamFailure,
} from './api'
import { machinesState } from './machines'
import { findSession, replaceStarted, replaceStartedTeam } from './sessions'
import { showNotTaken } from './teamTasks'
import { hasTeams, hasWorkers, isSamePlace, sessionAt } from './teams'
import { texts } from './texts'

export function isInTeam(at: SessionPlace): boolean {
  const session = sessionAt(at)
  if (!hasTeams() || session === null) return false
  return session.lead !== null || session.team !== null || hasWorkers(session)
}

export function isTeamRunElsewhere(at: SessionPlace): boolean {
  const session = sessionAt(at)
  if (!hasTeams() || session === null) return false
  const lead = session.lead ? findSession(session.lead.session)?.session : session
  const hub = lead?.team?.hub ?? null
  return hub !== null && hub !== machinesState.hubId
}

export function whyNotTaken(e: ApiError, say: (why: string) => string): string {
  return e instanceof TeamUnreachable ? texts.cantReachTeam(e.members) : say(reasonOf(e))
}

export async function takeWholeTeam(
  at: SessionPlace,
  { resumes = false } = {},
): Promise<TeamFailure | null> {
  const failed = await replaceStartedTeam(at.machine, () => takeOverTeam(at, resumes))
  const own = failed.find((f) => isSamePlace(f.session, at)) ?? null
  const others = failed.filter((f) => f !== own)
  if (others.length > 0) showNotTaken(at, others)
  return own
}

export async function takeOverConversation(at: SessionPlace): Promise<TeamFailure | null> {
  if (isInTeam(at)) return takeWholeTeam(at)
  await replaceStarted(at.id, at.machine, () => takeOver(at.id, at.machine))
  return null
}
