// Where the view of each Markdown file being edited was, for as long as its `EditDoc` lives; the
// editor keeps its own place, and a file only read keeps it with its tab (fileTabs.ts).
import type { EditDoc } from './edit/edits'
import type { RenderedPlace } from './fileTabs'

const places = new WeakMap<EditDoc, RenderedPlace>()

export function placeOf(doc: EditDoc): RenderedPlace {
  let place = places.get(doc)
  if (!place) places.set(doc, (place = { scroll: null, lineShown: null }))
  return place
}
