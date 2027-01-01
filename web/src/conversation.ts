import type { Item, ItemsView, Mail, Request, Session, ToolItem } from './api'
import { asked } from './asked'
import type { SessionEvent } from './events'
import { texts } from './texts'

export type Applied = 'done' | 'read-again'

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
        title: asked(request),
        label: d.outcome === 'answered' ? (d.label ?? null) : null,
        ...(d.by ? { by: d.by } : {}),
      })
      break
    }
    case 'session.turn_started':
      view.turnRunning = true
      break
    case 'session.compact_started':
      items.push({
        type: 'compaction',
        trigger: d.trigger === 'auto' || d.trigger === 'hub' ? d.trigger : 'manual',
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
      const was = view.session
      const now = d as Session
      view.session = now
      if (now.state === 'ended') {
        view.turnRunning = false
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
      } else if (was.state === 'ended' || (was.returning && !now.returning)) {
        return 'read-again'
      }
      break
    }
  }
  return 'done'
}

export function compactionBusy(view: ItemsView): boolean {
  return (
    view.queued.some((q) => q.command?.name === 'compact') ||
    view.items.some((i) => i.type === 'compaction' && i.trigger !== 'auto' && i.state === 'pending')
  )
}

interface Extras {
  pictures?: string[]
  mail?: Mail
  notes?: Mail[]
}

function extrasOf(prompt: Extras): Extras {
  return {
    ...(prompt.pictures?.length ? { pictures: prompt.pictures } : {}),
    ...(prompt.mail ? { mail: prompt.mail } : {}),
    ...(prompt.notes?.length ? { notes: prompt.notes } : {}),
  }
}

function failPending(items: Item[]): void {
  for (const i of items) if (i.type === 'compaction' && i.state === 'pending') i.state = 'failed'
}

function findLast(items: Item[], test: (i: Item) => boolean): Item | undefined {
  for (let i = items.length - 1; i >= 0; i--) if (test(items[i]!)) return items[i]
  return undefined
}
