// What is picked and typed in the card of a request and not sent yet (PRD-70), by conversation
// (`<machine>/<id>`, as the drafts) and request. In this page's memory only: it outlives switching
// to another conversation, not loading the page again, and goes once the request is closed.
import { reactive } from 'vue'
import type { MachineId } from './api'
import { machineOf } from './machines'

export interface QuestionDraft {
  /** The ids of the options picked. */
  picked: string[]
  /** Whether the answer typed is picked. */
  own: boolean
  /** What is typed; kept while another option is picked. */
  text: string
}

export interface RequestDraft {
  /** By question id. */
  questions: Record<string, QuestionDraft>
  /** The message to send instead of an answer. */
  reply: string
}

const drafts = new Map<string, Map<string, RequestDraft>>()

/** Whether the Hub of machine `m` takes a message as the answer to a request. */
export const takesReplies = (m: MachineId): boolean =>
  m === 'local' || (machineOf(m)?.features?.includes('request-replies') ?? false)

/** The draft of `requestId` in `conversation`, reactive; an empty one when there is none. */
export function requestDraft(conversation: string, requestId: string): RequestDraft {
  const mine = drafts.get(conversation) ?? new Map<string, RequestDraft>()
  drafts.set(conversation, mine)
  const draft = mine.get(requestId) ?? reactive<RequestDraft>({ questions: {}, reply: '' })
  mine.set(requestId, draft)
  return draft
}

/** Forgets the drafts of `conversation` but those of the requests `open`. */
export function keepRequestDrafts(conversation: string, open: string[]): void {
  const mine = drafts.get(conversation)
  if (!mine) return
  for (const id of [...mine.keys()]) if (!open.includes(id)) mine.delete(id)
  if (mine.size === 0) drafts.delete(conversation)
}

export function clearRequestDrafts(): void {
  drafts.clear()
}
