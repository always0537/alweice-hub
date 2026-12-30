// The browser does not scroll a strip sideways for a wheel that turns up and down.

/** In px, where the browser gives the wheel in lines (Firefox). */
const LINE = 16

/** Not for Shift: the browser goes sideways itself. The listener must not be passive. */
export function scrollSideways(e: WheelEvent): void {
  const strip = e.currentTarget as HTMLElement
  if (e.ctrlKey || e.shiftKey || e.deltaX !== 0) return
  if (strip.scrollWidth <= strip.clientWidth) return
  e.preventDefault()
  const unit =
    e.deltaMode === WheelEvent.DOM_DELTA_LINE
      ? LINE
      : e.deltaMode === WheelEvent.DOM_DELTA_PAGE
        ? strip.clientWidth
        : 1
  strip.scrollLeft += e.deltaY * unit
}
