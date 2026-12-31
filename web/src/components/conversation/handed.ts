import { computed, inject, type ComputedRef, type InjectionKey } from 'vue'
import type { Ask, Item, MachineId, Request, ToolItem } from '../../api'
import { machineOf } from '../../machines'
import {
  areAllListed,
  findSession,
  isOwn,
  machineBlock,
  type PlacedSession,
  titleOf,
} from '../../sessions'
import { texts } from '../../texts'
import { askOf, workerName } from './team'
import { isAskUser } from './tools'

export const leadKey: InjectionKey<ComputedRef<string>> = Symbol('lead')

export interface Handed {
  key: string
  worker: string
  note: string | null
  request: { machine: MachineId; session: string; asked: Request } | null
  canAnswer: boolean
  whyNot: string | null
  result: string | null
}

export const requestKey = (conversation: string, requestId: string): string =>
  `${conversation}/${requestId}`

function whyMachineCant(m: MachineId): string | null {
  const block = machineBlock(m)
  return block && texts.cantAnswerNow[block](machineOf(m)?.name ?? m)
}

export function handedOf(worker: PlacedSession, ask: Ask, note: string | null): Handed {
  const { machine, session } = worker
  const own = isOwn(session, machine)
  const result =
    ask.outcome !== null
      ? (ask.outcome.label ?? texts.cancelled)
      : session.state === 'ended'
        ? texts.noLongerNeeded
        : null
  const whyNot = whyMachineCant(machine) ?? (own === false ? texts.workerElsewhere : null)
  return {
    key: requestKey(`${machine}/${session.id}`, ask.requestId),
    worker: titleOf(session),
    note,
    request: { machine, session: session.id, asked: ask.request },
    canAnswer: own === true && whyNot === null,
    whyNot,
    result,
  }
}

function withoutRequest(
  tool: ToolItem,
  id: string,
  note: string | null,
  machine: MachineId | null,
): Handed {
  const whyNot = machine === null ? null : whyMachineCant(machine)
  return {
    key: tool.toolCallId ?? '',
    worker: workerName(id),
    note,
    request: null,
    canAnswer: false,
    whyNot,
    result: whyNot === null ? texts.noLongerNeeded : null,
  }
}

function handedBy(lead: string, tool: ToolItem): Handed | null {
  const { worker: id, request: requestId, note } = askOf(tool)
  if (tool.ok === false || id === null) return null
  const found = findSession(id)
  const isMine = found?.session.lead?.session === lead
  const ask = isMine ? found.session.asks.find((a) => a.requestId === requestId) : undefined
  if (tool.ok === null) return found && ask?.to === 'user' ? handedOf(found, ask, note) : null
  if (found && ask) return handedOf(found, ask, ask.note ?? note)
  if (!found && !areAllListed()) return null
  return withoutRequest(tool, id, note, isMine ? found.machine : null)
}

export function useHanded(item: () => Item): ComputedRef<Handed | null> {
  const lead = inject(leadKey, () => computed(() => ''), true)
  return computed(() => {
    const shown = item()
    return shown.type === 'tool' && isAskUser(shown) ? handedBy(lead.value, shown) : null
  })
}
