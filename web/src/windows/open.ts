// Opening a detached window, and bringing a window of this group to the front (PRD-42 I8). Both go
// by the window's name: `opener.focus()` brings nothing to the front (ADR-42-4). Called in a click,
// or right after one: the browser blocks a window opened at any other time, unless the user lets
// this site open them.
import { randomId } from './ask'
import { me, nameOf } from './me'
import { isOpen } from './messages'
import { dropRecord, putRecord, type WindowRecord } from './records'

/** How far from this window's corner a window without a place of its own opens. */
const OFFSET = 30

/** Where a window of this size opens that has no place of its own. */
export const besideThis = ({ width, height }: { width: number; height: number }) => ({
  x: window.screenX + OFFSET,
  y: window.screenY + OFFSET,
  width,
  height,
})

function featuresOf(bounds: WindowRecord['bounds']): string {
  const { x, y, width, height } =
    bounds ?? besideThis({ width: window.innerWidth, height: window.innerHeight })
  return `popup,left=${x},top=${y},width=${width},height=${height}`
}

/** Whether nothing was loaded in it yet: `window.open` with a name nobody has makes such a one. */
function isBlank(w: Window): boolean {
  try {
    return w.location.href === 'about:blank'
  } catch {
    // It shows another site.
    return false
  }
}

/**
 * Opens window `id` of this group, a new one when left out, which starts from `record`; one that is
 * open already is not loaded again. `false`: the browser blocked it. Everything is done before this
 * returns, as the click counts for a moment only.
 */
export function openWindow(record: Omit<WindowRecord, 'v' | 'at'>, id?: string): boolean {
  if (me.value === null) return false
  const { group } = me.value
  const which = id ?? randomId()
  putRecord(which, { ...record, v: 1, at: Date.now() })
  const opened = window.open('', nameOf({ group, id: which }), featuresOf(record.bounds))
  if (opened === null) {
    if (id === undefined) dropRecord(which)
    return false
  }
  if (isBlank(opened)) {
    opened.__hubComing = true
    opened.location.replace('/')
  }
  return true
}

/**
 * Brings window `id` of this group to the front, if it is still there. Not one whose page did not
 * come yet: that could be told nothing, and its record is what it starts from.
 */
export async function bringToFront(id: string): Promise<boolean> {
  if (me.value === null) return false
  const name = nameOf({ group: me.value.group, id })
  const answered = await isOpen(id)
  // Asked for by its name even when it is silent: it may be busy, loading, or frozen.
  const found = window.open('', name)
  if (found === null) return false
  if (!isBlank(found)) {
    found.focus()
    return true
  }
  if (found.__hubComing) return false
  found.close()
  // One that answers was opened again by the browser itself, which then does not find it by name.
  if (!answered) dropRecord(id)
  return false
}
