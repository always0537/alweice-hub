// What later parts of the files panel put at its bottom (PRD-38), under the tree and outside
// its scrolling: the selection bar (order 10), the paste progress (20), the upload progress (30).
// The result notice comes after all of them. A part is of each file list, or of the whole panel
// and there once (PRD-43 I5).
import { type Component, markRaw, shallowReactive } from 'vue'

/** `pane`: at the bottom of every list. `area`: once, below them all; it is in no list, so it
 *  cannot take one with `usePane()`. */
export type FooterScope = 'pane' | 'area'

export interface PanelFooterPart {
  id: string
  order: number
  component: Component
  scope: FooterScope
}

/** The parts, by `order`. */
export const panelFooter = shallowReactive<PanelFooterPart[]>([])

/** Puts `component` at the bottom `scope` says; one added again under `id` replaces it. */
export function addPanelFooter(
  id: string,
  order: number,
  component: Component,
  scope: FooterScope,
): void {
  const kept = panelFooter.filter((p) => p.id !== id)
  kept.push({ id, order, component: markRaw(component), scope })
  kept.sort((a, b) => a.order - b.order)
  panelFooter.splice(0, panelFooter.length, ...kept)
}
