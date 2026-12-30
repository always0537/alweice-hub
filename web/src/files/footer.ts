import { type Component, markRaw, shallowReactive } from 'vue'

export type FooterScope = 'pane' | 'area'

export interface PanelFooterPart {
  id: string
  order: number
  component: Component
  scope: FooterScope
}

export const panelFooter = shallowReactive<PanelFooterPart[]>([])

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
