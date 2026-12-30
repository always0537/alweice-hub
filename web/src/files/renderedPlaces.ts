import type { EditDoc } from './edit/edits'
import type { RenderedPlace } from './fileTabs'

const places = new WeakMap<EditDoc, RenderedPlace>()

export function placeOf(doc: EditDoc): RenderedPlace {
  let place = places.get(doc)
  if (!place) places.set(doc, (place = { scroll: null, lineShown: null }))
  return place
}
