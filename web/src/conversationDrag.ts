import { computed, shallowRef } from 'vue'
import type { SessionPlace } from './api'
import type { PlacedSession } from './sessions'
import { joinTeam, leaveTeam } from './teamTasks'
import { canJoin, hasTeams, isSamePlace, placeOf, sessionAt } from './teams'
import { touchPrimary } from './touch'

export const CONVERSATION_TYPE = 'application/x-alweice-conversation'

const NO_TEAM = 'no team'
type Target = SessionPlace | typeof NO_TEAM

const source = shallowRef<SessionPlace | null>(null)
const target = shallowRef<Target | null>(null)

export const canDragConversations = (): boolean => hasTeams() && !touchPrimary()

export const canDragOut = computed(
  () => source.value !== null && (sessionAt(source.value)?.lead ?? null) !== null,
)
export const isOverNoTeam = computed(() => target.value === NO_TEAM)

export function isOverTeamOf(lead: SessionPlace): boolean {
  return target.value !== null && target.value !== NO_TEAM && isSamePlace(target.value, lead)
}

export function startConversationDrag(e: DragEvent, dragged: SessionPlace): void {
  if (!canDragConversations()) return
  const { machine, id } = dragged
  e.dataTransfer?.setData(CONVERSATION_TYPE, JSON.stringify({ machine, id }))
  source.value = { machine, id }
}

export function endConversationDrag(): void {
  source.value = null
  target.value = null
}

function accept(e: DragEvent, to: Target): void {
  e.preventDefault()
  if (e.dataTransfer) e.dataTransfer.dropEffect = 'move'
  target.value = to
}

export function dragOverTeam(e: DragEvent, lead: PlacedSession): void {
  if (source.value !== null && canJoin(source.value, lead)) accept(e, placeOf(lead))
}

export function dragOverNoTeam(e: DragEvent): void {
  if (canDragOut.value) accept(e, NO_TEAM)
}

export function dragOverSidebar(e: DragEvent): void {
  if (!e.defaultPrevented) target.value = null
}

export function dragOutOfSidebar(e: DragEvent): void {
  const sidebar = e.currentTarget as Node
  if (!(e.relatedTarget instanceof Node && sidebar.contains(e.relatedTarget))) target.value = null
}

export function dropOnTeam(e: DragEvent, lead: PlacedSession): void {
  const moved = source.value
  if (moved === null || sessionAt(moved) === null || !canJoin(moved, lead)) return
  e.preventDefault()
  endConversationDrag()
  joinTeam(moved, placeOf(lead))
}

export function dropOnNoTeam(e: DragEvent): void {
  const moved = source.value
  if (moved === null || !canDragOut.value) return
  e.preventDefault()
  endConversationDrag()
  leaveTeam(moved)
}

window.addEventListener('dragend', endConversationDrag)
// A card removed while dragged gets no `dragend`. No pointer moves during a drag.
window.addEventListener('pointermove', endConversationDrag)
