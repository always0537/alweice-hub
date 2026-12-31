import { diffLines } from 'diff'
import type { Item, ToolDiff, ToolItem, ToolKind } from '../../api'
import { texts } from '../../texts'
import type { IconName } from '../ui/icons'

const icons: Partial<Record<ToolKind, IconName>> = {
  read: 'file',
  edit: 'pencil',
  write: 'pencil',
  delete: 'close',
  move: 'files',
  search: 'search',
  execute: 'terminal',
  fetch: 'globe',
  web_search: 'globe',
  todos: 'list',
  think: 'info',
  team: 'layers',
}

export function toolIcon(kind: ToolKind | null): IconName {
  return (kind && icons[kind]) || 'bolt'
}

export const isAskUser = (item: Item): boolean =>
  item.type === 'tool' && item.kind === 'team' && item.target === 'ask_user'

export function toolVerb(tool: ToolItem): string | null {
  const kind = tool.kind ?? null
  if (kind === null) return null
  if (kind === 'team') return texts.teamVerb[tool.target ?? ''] ?? texts.toolVerb.team
  return texts.toolVerb[kind] ?? texts.toolVerb.other
}

export function stripAnsi(s: string): string {
  return s.replace(/\x1b\[[0-9;?]*[A-Za-z]/g, '')
}

export const codeText = 'm-0 font-mono text-[12.5px] leading-[1.55] whitespace-pre'
export const codePre = `scroll-thin max-h-64 overflow-auto ${codeText}`

export type DiffRow = { line: string; kind: 'add' | 'del' | 'ctx' | 'gap' }

const diffCache = new WeakMap<ToolDiff, DiffRow[]>()

export function diffRows(diff: ToolDiff): DiffRow[] {
  const cached = diffCache.get(diff)
  if (cached) return cached
  const rows = diffLines(diff.oldText ?? '', diff.newText).flatMap((part) =>
    part.value
      .replace(/\n$/, '')
      .split('\n')
      .map((line): DiffRow => ({ line, kind: part.added ? 'add' : part.removed ? 'del' : 'ctx' })),
  )
  diffCache.set(diff, rows)
  return rows
}
