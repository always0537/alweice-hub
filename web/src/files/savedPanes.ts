// The file lists as the browser keeps them (PRD-43): where the main one is pinned, the lists added
// and which of them is current. As with each conversation's place (panel.ts): per window in
// sessionStorage, every change also in localStorage, where a new window starts from, and both
// forgotten on signing out. How far a list is scrolled is not kept.
import { clampWidth } from '../workspace/layout'
import type { PanelLocation } from './panel'

/** This window's lists (sessionStorage). */
export const PANES_KEY = 'alweice-hub-panes'
/** The lists of the window changed last, where a new window starts (localStorage). */
export const PANES_LAST_KEY = 'alweice-hub-panes-last'

export type SavedPane = PanelLocation & { width: number }

export interface SavedPanes {
  /** Where the main list is pinned; `null` when it is not. */
  pinned: PanelLocation | null
  /** The lists added, from the left. */
  extra: SavedPane[]
  /** Which one a narrow screen shows: 0 for the main one, then those added in their order. */
  active: number
}

const isText = (x: unknown): x is string => typeof x === 'string'

/** `x`, read from storage, as a place; `null` when it is not one. */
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
    // Not what was written: as if nothing was.
  }
  const { pinned, extra, active } = (typeof saved === 'object' && saved !== null ? saved : {}) as {
    pinned?: unknown
    extra?: unknown
    active?: unknown
  }
  const read = Array.isArray(extra) ? extra.map(asPane) : []
  const good = read.filter((p) => p !== null)
  // Counted among the lists as they were written, before any that cannot be read is left out.
  const current = typeof active === 'number' ? read[active - 1] : null
  return {
    pinned: asLocation(pinned),
    extra: good,
    active: current ? good.indexOf(current) + 1 : 0,
  }
}

/**
 * The lists this window starts with. They are its own from then on, also when unchanged: loaded
 * again, it does not take up what another window pinned since.
 */
export function readPanes(): SavedPanes {
  let saved: SavedPanes = { pinned: null, extra: [], active: 0 }
  try {
    saved = parse(sessionStorage.getItem(PANES_KEY) ?? localStorage.getItem(PANES_LAST_KEY))
    sessionStorage.setItem(PANES_KEY, asText(saved))
  } catch {
    // Storage unavailable: what was read, if anything, still counts.
  }
  return saved
}

export function writePanes(panes: SavedPanes): void {
  const saved = asText(panes)
  try {
    sessionStorage.setItem(PANES_KEY, saved)
    localStorage.setItem(PANES_LAST_KEY, saved)
  } catch {
    // Storage unavailable (private mode, quota): only what loading the page again finds is lost.
  }
}

export function forgetPanes(): void {
  try {
    sessionStorage.removeItem(PANES_KEY)
    localStorage.removeItem(PANES_LAST_KEY)
  } catch {
    // Nothing kept that could be forgotten.
  }
}
