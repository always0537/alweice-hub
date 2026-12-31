import { reactive } from 'vue'
import type { MachineId } from './api'
import { machineOf } from './machines'

export interface QuestionDraft {
  picked: string[]
  own: boolean
  text: string
}

export interface RequestDraft {
  questions: Record<string, QuestionDraft>
  reply: string
  sending: boolean
}

const drafts = new Map<string, Map<string, RequestDraft>>()

export const takesReplies = (m: MachineId): boolean =>
  m === 'local' || (machineOf(m)?.features?.includes('request-replies') ?? false)

export function requestDraft(conversation: string, requestId: string): RequestDraft {
  const mine = drafts.get(conversation) ?? new Map<string, RequestDraft>()
  drafts.set(conversation, mine)
  const draft = mine.get(requestId) ?? reactive<RequestDraft>({ questions: {}, reply: '', sending: false })
  mine.set(requestId, draft)
  return draft
}

export function keepRequestDrafts(conversation: string, open: string[]): void {
  const mine = drafts.get(conversation)
  if (!mine) return
  for (const id of [...mine.keys()]) if (!open.includes(id)) mine.delete(id)
  if (mine.size === 0) drafts.delete(conversation)
}

export function clearRequestDrafts(): void {
  drafts.clear()
}
