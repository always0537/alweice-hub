// `opener.focus()` brings nothing to the front; `window.open` with the name does. Browsers block it
// outside a click.
import { randomId } from './ask'
import { me, nameOf } from './me'
import { isOpen } from './messages'
import { dropRecord, putRecord, type WindowRecord } from './records'

const OFFSET = 30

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

/** `window.open` with a name nobody has makes a blank window. */
function isBlank(w: Window): boolean {
  try {
    return w.location.href === 'about:blank'
  } catch {
    // Reading a window that shows another site throws.
    return false
  }
}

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

export async function bringToFront(id: string): Promise<boolean> {
  if (me.value === null) return false
  const name = nameOf({ group: me.value.group, id })
  const answered = await isOpen(id)
  const found = window.open('', name)
  if (found === null) return false
  if (!isBlank(found)) {
    found.focus()
    return true
  }
  if (found.__hubComing) return false
  found.close()
  // A window the browser itself opened again answers, but is not found by its name.
  if (!answered) dropRecord(id)
  return false
}
