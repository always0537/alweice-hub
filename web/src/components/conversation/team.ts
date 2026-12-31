import type { ToolItem } from '../../api'
import { findSession, titleOf } from '../../sessions'

type Fields = Partial<Record<string, unknown>>

function fieldsOf(json: string | null | undefined): Fields {
  try {
    const value: unknown = JSON.parse(json ?? '')
    return typeof value === 'object' && value !== null ? (value as Fields) : {}
  } catch {
    return {}
  }
}

const textOf = (value: unknown): string | null =>
  typeof value === 'string' && value !== '' ? value : null

export function workerName(id: string): string {
  const found = findSession(id)
  return found ? titleOf(found.session) : id
}

function openedWorker(tool: ToolItem): string | null {
  const id = textOf(fieldsOf(tool.output?.split('\n')[0]).session)
  const given = textOf(fieldsOf(tool.input).title)
  if (id === null) return given
  return findSession(id) ? workerName(id) : (given ?? id)
}

export function toolTarget(tool: ToolItem): string | null {
  const target = tool.target ?? null
  if (tool.kind !== 'team') return target
  if (target === 'create_worker') return openedWorker(tool)
  const id = textOf(fieldsOf(tool.input).worker)
  return id === null ? null : workerName(id)
}

export function askOf(tool: ToolItem) {
  const { worker, request, note } = fieldsOf(tool.input)
  return { worker: textOf(worker), request: textOf(request), note: textOf(note) }
}
