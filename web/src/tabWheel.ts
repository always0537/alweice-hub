// The mouse wheel on a strip of tabs that scrolls sideways (PRD-70): a wheel only turns up and down,
// which the browser does not take for a strip with nothing above or below.

/** What a line stands for, in px, where the browser gives the wheel in lines (Firefox). */
const LINE = 16

/**
 * Scrolls the strip the listener is on sideways: down goes right, up goes left. Not passive: the
 * page around the strip must not scroll too. Left to the browser: a strip whose tabs all fit, Ctrl
 * (zoom), Shift (the browser goes sideways itself) and a touchpad's own sideways movement.
 */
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
