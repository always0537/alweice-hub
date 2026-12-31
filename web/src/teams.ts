import type { Session, SessionPlace } from './api'
import { machinesState } from './machines'
import { findSession, isAtWork, sessionsOf, workersOf, type PlacedSession } from './sessions'

export const hasTeams = (): boolean => machinesState.localFeatures.includes('session-teams')

export const placeOf = ({ machine, session }: PlacedSession): SessionPlace => ({
  machine,
  id: session.id,
})

export const isSamePlace = (a: SessionPlace, b: SessionPlace): boolean =>
  a.machine === b.machine && a.id === b.id

export function sessionAt({ machine, id }: SessionPlace): Session | null {
  return sessionsOf(machine).sessions?.find((s) => s.id === id) ?? null
}

export function countWorkers(lead: Session): { count: number; working: number } {
  const seen = workersOf(lead.id)
  const unseen = (lead.team?.elsewhere ?? []).filter((w) => findSession(w.session) === null)
  return {
    count: seen.length + unseen.length,
    working: seen.filter((w) => isAtWork(w.session)).length,
  }
}

export function leadsOtherAgents(lead: PlacedSession): boolean {
  const { machine, session } = lead
  const isOther = (w: PlacedSession) =>
    w.machine !== machine || w.session.agentId !== session.agentId
  const seen = workersOf(session.id)
  return session.lead === null && (seen.some(isOther) || countWorkers(session).count > seen.length)
}

export const hasWorkers = (s: Session): boolean => s.lead === null && countWorkers(s).count > 0

export function canJoin(moved: SessionPlace, lead: PlacedSession): boolean {
  return (
    lead.session.lead === null &&
    !isSamePlace(moved, placeOf(lead)) &&
    sessionAt(moved)?.lead?.session !== lead.session.id
  )
}

export function leadsToJoin(moved: SessionPlace): PlacedSession[] {
  return machinesState.order
    .flatMap((machine) =>
      (sessionsOf(machine).sessions ?? []).map((session) => ({ machine, session })),
    )
    .filter((lead) => canJoin(moved, lead))
    .sort((a, b) => b.session.updatedAt - a.session.updatedAt)
}
