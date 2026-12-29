// A live conversation on screen: the snapshot `GET /api/sessions/{id}/items` gave, with the
// session's events applied on top, folded the way the core folds them (pieces of one message
// joined, thinking in a row joined into one entry with a blank line where its message changes, a
// tool card's result on its card, a closed request kept as an entry). A tool result
// writes its `ok` and `output`, replaces the card's diff, title, kind, target and todos only
// where it has one (so a result without todos keeps the call's), and keeps `truncated` once
// either side set it; older events without these fields leave them `null` and `false`. A picture
// card (PRD-24 I8) takes its picture's path and title from the call and its id from the result.
// A compaction (PRD-21) is pushed `pending` when it starts; when it ends the last pending one
// loses its `state` (it succeeded) or becomes `failed`, and one still pending when the turn ends
// or the session ends becomes `failed`. A queued command that is dropped leaves no "Not sent".
// A prompt the agent read while it worked keeps `midTurn` (PRD-49). A deferred one, which the agent
// reads only with the next message, stays in `queued`, also once the session ended: a resumed agent
// still reads it, so it is not "Not sent". It goes only when the content is read again.

import type { Item, ItemsView, Mail, Request, Session, ToolItem } from './api'
import type { SessionEvent } from './events'
import { texts } from './texts'

/** What applying an event asks of the page. */
export type Applied = 'done' | 'read-again'

/**
 * Applies one event of the view's session to it, in place (`seq` included). Answers
 * `read-again` when the session runs again after it had ended (resumed elsewhere): its content
 * is then to be read again.
 */
export function applyEvent(view: ItemsView, e: SessionEvent): Applied {
  view.seq = Math.max(view.seq, e.seq)
  const d = e.data
  const items = view.items
  switch (e.type) {
    case 'session.text': {
      const last = items.at(-1)
      if (last?.type === 'assistant' && last.messageId === d.messageId) last.text += d.delta
      else items.push({ type: 'assistant', text: d.delta, messageId: d.messageId })
      break
    }
    case 'session.thinking': {
      const last = items.at(-1)
      if (last?.type === 'thinking') {
        if (last.messageId !== d.messageId) {
          last.text += '\n\n'
          last.messageId = d.messageId
        }
        last.text += d.delta
      } else items.push({ type: 'thinking', text: d.delta, messageId: d.messageId })
      break
    }
    case 'session.tool_call': {
      const card: ToolItem = {
        type: 'tool',
        title: d.title,
        ok: null,
        toolCallId: d.toolCallId,
        kind: d.kind ?? null,
        target: d.target ?? null,
        input: d.input ?? null,
        output: null,
        diff: d.diff ?? null,
        todos: d.todos ?? null,
        truncated: d.truncated ?? false,
      }
      // A picture card (PRD-24 I8): the path and title come from the call, the id from the result.
      if (d.picture != null)
        card.picture = { id: null, path: d.picture.path, title: d.picture.title ?? null }
      items.push(card)
      break
    }
    case 'session.tool_result': {
      const card = findLast(items, (i) => i.type === 'tool' && i.toolCallId === d.toolCallId)
      if (card?.type !== 'tool') break
      card.ok = d.ok
      card.output = d.output ?? null
      if (d.diff != null) card.diff = d.diff
      if (d.title != null) card.title = d.title
      if (d.kind != null) card.kind = d.kind
      if (d.target != null) card.target = d.target
      if (d.todos != null) card.todos = d.todos
      if (d.picture != null && card.picture) card.picture.id = d.picture.id
      card.truncated = (card.truncated ?? false) || (d.truncated ?? false)
      break
    }
    case 'session.request': {
      const request = d as Request
      view.pending = [...view.pending.filter((r) => r.requestId !== request.requestId), request]
      break
    }
    case 'session.request_closed': {
      const request = view.pending.find((r) => r.requestId === d.requestId)
      if (!request) break
      view.pending = view.pending.filter((r) => r !== request)
      items.push({
        type: 'request',
        kind: request.kind,
        title: request.title,
        label: d.outcome === 'answered' ? (d.label ?? null) : null,
      })
      break
    }
    case 'session.turn_started':
      view.turnRunning = true
      break
    case 'session.compact_started':
      items.push({
        type: 'compaction',
        trigger: d.trigger === 'auto' ? 'auto' : 'manual',
        state: 'pending',
      })
      break
    case 'session.compact_ended': {
      const c = findLast(items, (i) => i.type === 'compaction' && i.state === 'pending')
      if (c?.type !== 'compaction') break
      if (d.ok === true) delete c.state
      else c.state = 'failed'
      break
    }
    case 'session.turn_ended':
      view.turnRunning = false
      failPending(items)
      if (d.reason === 'interrupted') items.push({ type: 'notice', text: texts.interrupted })
      else if (d.reason === 'error') {
        items.push({ type: 'notice', text: texts.turnError(String(d.message ?? '')) })
      }
      break
    case 'session.prompt_queued':
      if (!view.queued.some((q) => q.queueId === d.queueId)) {
        view.queued.push(
          d.command
            ? { queueId: d.queueId, text: d.text, command: { name: d.command.name } }
            : { queueId: d.queueId, text: d.text, ...extrasOf(d) },
        )
      }
      break
    case 'session.user_message':
      view.queued = view.queued.filter((q) => q.queueId !== d.queueId)
      items.push(
        d.midTurn
          ? { type: 'user', text: d.text, midTurn: true, ...extrasOf(d) }
          : { type: 'user', text: d.text, ...extrasOf(d) },
      )
      break
    case 'session.prompt_deferred': {
      const queued = view.queued.find((q) => q.queueId === d.queueId)
      if (queued) queued.deferred = true
      break
    }
    case 'session.send_now':
      view.sendingNow = d.sending
      break
    case 'session.prompt_dropped': {
      const queued = view.queued.find((q) => q.queueId === d.queueId)
      if (!queued) break
      view.queued = view.queued.filter((q) => q !== queued)
      // A dropped command just goes away (PRD-21); only a message is marked "Not sent".
      if (queued.command) break
      items.push({ type: 'user', text: queued.text, sent: false, ...extrasOf(queued) })
      break
    }
    case 'session.model_changed':
      view.model = d.model
      break
    case 'session.mode_changed':
      view.mode = d.mode
      break
    case 'session.effort_changed':
      view.efforts = d.efforts
      view.effort = d.effort
      break
    case 'session.usage':
      view.usage = { used: d.used, size: d.size }
      break
    case 'session.state':
      view.models = d.models ?? null
      view.modes = d.modes ?? null
      view.model = d.model ?? null
      view.mode = d.mode ?? null
      view.efforts = d.efforts ?? null
      view.effort = d.effort ?? null
      break
    case 'session.updated': {
      const was = view.session.state
      const now = d as Session
      view.session = now
      if (now.state === 'ended') {
        // What was on screen stays, marks included ("Not sent", "Cancelled"): not read again.
        view.turnRunning = false
        // The core cannot fold the end of a session into a compaction still running.
        failPending(items)
        view.pending = []
        view.queued = view.queued.filter((q) => q.deferred)
        view.sendingNow = false
        view.canSendNow = false
        view.models = null
        view.modes = null
        view.model = null
        view.mode = null
        view.efforts = null
        view.effort = null
        view.usage = null
      } else if (was === 'ended') {
        return 'read-again'
      }
      break
    }
  }
  return 'done'
}

/**
 * Whether a compaction the compact button would start is under way: one is queued, or a manual
 * one has not ended (PRD-21). An automatic one running does not count.
 */
export function compactionBusy(view: ItemsView): boolean {
  return (
    view.queued.some((q) => q.command?.name === 'compact') ||
    view.items.some((i) => i.type === 'compaction' && i.trigger === 'manual' && i.state === 'pending')
  )
}

/**
 * The `pictures` (PRD-51) and `mail` (PRD-57) of a prompt, for the entry made of it: no such key
 * when it has none.
 */
function extrasOf(prompt: { pictures?: string[]; mail?: Mail }): { pictures?: string[]; mail?: Mail } {
  return {
    ...(prompt.pictures?.length ? { pictures: prompt.pictures } : {}),
    ...(prompt.mail ? { mail: prompt.mail } : {}),
  }
}

/** Marks every compaction still pending as failed. */
function failPending(items: Item[]): void {
  for (const i of items) if (i.type === 'compaction' && i.state === 'pending') i.state = 'failed'
}

function findLast(items: Item[], test: (i: Item) => boolean): Item | undefined {
  for (let i = items.length - 1; i >= 0; i--) if (test(items[i]!)) return items[i]
  return undefined
}
