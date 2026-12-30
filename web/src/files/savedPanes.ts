import { clampWidth } from '../workspace/layout'
import type { PanelLocation } from './panel'

export const PANES_KEY = 'alweice-hub-panes'
export const PANES_LAST_KEY = 'alweice-hub-panes-last'

export type SavedPane = PanelLocation & { width: number }

export interface SavedPanes {
  pinned: PanelLocation | null
  extra: SavedPane[]
  /** As stored: 0 for the main list, then the added ones from 1. */
  active: number
}

const isText = (x: unknown): x is string => typeof x === 'string'

export function asLocation(x: unknown): PanelLocation | null {
  if (typeof x !== 'object' || x === null) return null
  const l = x as Record<string, unknown>
  if (!isText(l.machine) || !isText(l.root)) return null
  if (!Array.isArray(l.expanded) || !l.expanded.every(isText)) return null
  return { machine: l.machine, root: l.root, expanded: [...(l.expanded as string[])] }
}

function asPane(x: unknown): SavedPane | null {
  const loc = asLocation(x)
  const width = loc && (x as { width?: unknown }).width
  return loc && typeof width === 'number' ? { ...loc, width: clampWidth(width) } : null
}

const asText = ({ pinned, extra, active }: SavedPanes) => JSON.stringify({ pinned, extra, active })

function parse(raw: string | null): SavedPanes {
  let saved: unknown = null
  try {
    saved = JSON.parse(raw ?? 'null')
  } catch {
  }
  const { pinned, extra, active } = (typeof saved === 'object' && saved !== null ? saved : {}) as {
    pinned?: unknown
    extra?: unknown
    active?: unknown
  }
  const read = Array.isArray(extra) ? extra.map(asPane) : []
  const good = read.filter((p) => p !== null)
  const current = typeof active === 'number' ? read[active - 1] : null
  return {
    pinned: asLocation(pinned),
    extra: good,
    active: current ? good.indexOf(current) + 1 : 0,
  }
}

export function readPanes(): SavedPanes {
  let saved: SavedPanes = { pinned: null, extra: [], active: 0 }
  try {
    saved = parse(sessionStorage.getItem(PANES_KEY) ?? localStorage.getItem(PANES_LAST_KEY))
    sessionStorage.setItem(PANES_KEY, asText(saved))
  } catch {
  }
  return saved
}

export function writePanes(panes: SavedPanes): void {
  const saved = asText(panes)
  try {
    sessionStorage.setItem(PANES_KEY, saved)
    localStorage.setItem(PANES_LAST_KEY, saved)
  } catch {
    // Storage throws when it is full, or not allowed (private mode).
  }
}

export function forgetPanes(): void {
  try {
    sessionStorage.removeItem(PANES_KEY)
    localStorage.removeItem(PANES_LAST_KEY)
  } catch {
  }
}
