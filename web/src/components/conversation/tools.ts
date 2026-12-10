// What a tool card shows, read from the tool's kind (never from the kind of agent), and its
// diff worked out line by line here in the web app (ADR-07-1).
import { diffLines } from 'diff'
import type { ToolDiff, ToolKind } from '../../api'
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
}

/** The icon of a kind; `bolt` for the rest and for a tool without a kind. */
export function toolIcon(kind: ToolKind | null): IconName {
  return (kind && icons[kind]) || 'bolt'
}

/** The verb of a kind; `null` for a tool without a kind (its title is shown instead). */
export function toolVerb(kind: ToolKind | null): string | null {
  if (kind === null) return null
  return texts.toolVerb[kind] ?? texts.toolVerb.other
}

/** Takes out terminal color codes (`git diff --color` and the like). */
export function stripAnsi(s: string): string {
  return s.replace(/\x1b\[[0-9;?]*[A-Za-z]/g, '')
}

/** How a tool's output and a diff are set: monospace, scrolled when long, spaces kept. */
export const codePre =
  'scroll-thin m-0 max-h-64 overflow-auto font-mono text-[12.5px] leading-[1.55] whitespace-pre'

export type DiffRow = { line: string; kind: 'add' | 'del' | 'ctx' }

const diffCache = new WeakMap<ToolDiff, DiffRow[]>()

/**
 * A diff's lines, each added, removed or kept; a new file (`oldText` null) is all added.
 *
 * The rows are worked out once per `ToolDiff` object and cached, so the same object always gives
 * back the same array. That array is shared: callers must not change it (no `push`, `sort` or
 * editing its rows); copy it first.
 */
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
