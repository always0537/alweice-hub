// While dragging, a browser tells other windows only the type, so the type has the group in it.
import { effectScope, type EffectScope, onScopeDispose } from 'vue'
import { fieldsOf } from '../workspace/parts'
import { coverParts, setTabDragHooks, TAB_TYPE } from '../workspace/tabDrag'
import type { Target } from '../workspace/tabs'
import { me, settled } from './me'
import { onMessage, post } from './messages'
import { askFor, moveToNewWindow } from './move'
import { groupRecords } from './records'
import { canOpenAt } from './screens'

const TELL_MS = 3000
const SILENT_MS = 10_000

/** In lower case, as the browser gives it back. */
const typeOf = (group: string) => `${TAB_TYPE}.${group}`

let dragged: { key: string; telling: ReturnType<typeof setInterval> } | null = null

function start(e: DragEvent, key: string): void {
  const mine = me.value
  if (mine === null) return
  over()
  e.dataTransfer?.setData(typeOf(mine.group), JSON.stringify({ from: mine.id, key }))
  const tell = () => post('dragging', { on: true })
  tell()
  dragged = { key, telling: setInterval(tell, TELL_MS) }
}

function over(): void {
  if (dragged === null) return
  clearInterval(dragged.telling)
  dragged = null
  post('dragging', { on: false })
}

function isOutside({ screenX: x, screenY: y }: DragEvent): boolean {
  const { screenX: left, screenY: top, outerWidth, outerHeight } = window
  return x < left || x > left + outerWidth || y < top || y > top + outerHeight
}

/**
 * Esc cannot be told from letting go. After a drag of more than about 5 seconds the browser no
 * longer counts it as a click and blocks the window.
 */
function end(e: DragEvent, key: string): void {
  const goesOn = dragged !== null
  over()
  if (!goesOn || e.type !== 'dragend' || e.dataTransfer?.dropEffect !== 'none') return
  if (!isOutside(e)) return
  const { screenX: x, screenY: y } = e
  const { innerWidth: width, innerHeight: height } = window
  moveToNewWindow(key, canOpenAt(x, y) ? { x, y, width, height } : null)
}

const accepts = (e: DragEvent): boolean =>
  me.value !== null && (e.dataTransfer?.types.includes(typeOf(me.value.group)) ?? false)

function drop(e: DragEvent, to: Target): void {
  const mine = me.value
  if (mine === null) return
  let sent: unknown
  try {
    sent = JSON.parse(e.dataTransfer?.getData(typeOf(mine.group)) ?? '')
  } catch {
    return
  }
  const { from, key } = fieldsOf(sent) ?? {}
  if (typeof from !== 'string' || typeof key !== 'string') return
  if (from === mine.id || !groupRecords().has(from)) return
  void askFor({ from, key, to })
}

let scope: EffectScope | null = null

export async function startDrags(): Promise<void> {
  await settled
  if (me.value === null || scope) return
  scope = effectScope(true)
  scope.run(() => {
    setTabDragHooks({ start, end, accepts, drop })
    let silence: ReturnType<typeof setTimeout> | undefined
    const stops = [
      onMessage('dragging', ({ on }) => {
        if (typeof on !== 'boolean') return
        clearTimeout(silence)
        coverParts(on)
        if (on) silence = setTimeout(() => coverParts(false), SILENT_MS)
      }),
      // A tab button removed while dragged gets no `dragend`.
      onMessage('want', ({ key }) => {
        if (key === dragged?.key) over()
      }),
    ]
    onScopeDispose(() => {
      for (const stop of stops) stop()
      clearTimeout(silence)
      over()
      setTabDragHooks(null)
      coverParts(false)
    })
  })
}

export function stopDrags(): void {
  scope?.stop()
  scope = null
}
