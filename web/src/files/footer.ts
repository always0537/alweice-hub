// What later parts of the files panel put at its bottom (PRD-38), under the tree and outside
// its scrolling: the selection bar (order 10), the paste progress (20), the upload progress (30).
// The result notice comes after all of them.
import { type Component, markRaw, shallowReactive } from 'vue'

export interface PanelFooterPart {
  id: string
  order: number
  component: Component
}

/** The parts, by `order`. */
export const panelFooter = shallowReactive<PanelFooterPart[]>([])

/** Puts `component` at the bottom of the files panel; one added again under `id` replaces it. */
export function addPanelFooter(id: string, order: number, component: Component): void {
  const kept = panelFooter.filter((p) => p.id !== id)
  kept.push({ id, order, component: markRaw(component) })
  kept.sort((a, b) => a.order - b.order)
  panelFooter.splice(0, panelFooter.length, ...kept)
}
