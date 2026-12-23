// Windows on another screen than the main one's (PRD-42 I8). The browser puts one there only when it
// is allowed to ("window-management"), and otherwise at the edge of this screen. It asks the user
// when the screens are read, in a click; so that is done once a window of the group is on another
// screen, however it got there: then it can be opened there again. Browsers without this never ask.
import { effectScope, type EffectScope, onScopeDispose } from 'vue'
import type { Rect } from '../workspace/parts'
import { me, settled } from './me'
import { groupRecords } from './records'

let permission: PermissionStatus | null = null

/** Whether the point is on the screen this window is on. */
function isOnThisScreen(x: number, y: number): boolean {
  const { availLeft: left = 0, availTop: top = 0, width, height } = window.screen
  return x >= left && x < left + width && y >= top && y < top + height
}

/** Whether a window can be opened with its corner at this point. */
export const canOpenAt = (x: number, y: number): boolean =>
  permission?.state === 'granted' || isOnThisScreen(x, y)

const areaOf = (s: Screen): Rect => ({
  x: s.availLeft ?? 0,
  y: s.availTop ?? 0,
  width: s.availWidth,
  height: s.availHeight,
})

/** Every screen, when the browser may tell without asking the user; else the one this window is on. */
export async function screensNow(): Promise<Rect[]> {
  if (permission?.state === 'granted') {
    try {
      const details = await window.getScreenDetails?.()
      if (details) return details.screens.map(areaOf)
    } catch {
      // Taken back meanwhile.
    }
  }
  return [areaOf(window.screen)]
}

/** Whether a detached window of this group is on another screen than this one. */
const isSpread = (): boolean =>
  [...groupRecords()].some(([id, { bounds, left, waiting }]) => {
    if (id === me.value?.id || bounds === null || left !== undefined || waiting) return false
    return !isOnThisScreen(bounds.x + bounds.width / 2, bounds.y + bounds.height / 2)
  })

let scope: EffectScope | null = null

/** Knows from now on what the browser allows, and has it ask the user once when that is needed. */
export async function startScreens(): Promise<void> {
  await settled
  if (me.value === null || scope) return
  scope = effectScope(true)
  scope.run(() => {
    let asked = false
    const onClick = () => {
      if (asked || !me.value?.main || permission?.state !== 'prompt') return
      if (!window.screen.isExtended || !isSpread()) return
      asked = true
      // Refused, or no answer: windows go on opening on this screen.
      window.getScreenDetails?.().catch(() => {})
    }
    window.addEventListener('click', onClick, true)
    onScopeDispose(() => window.removeEventListener('click', onClick, true))
  })
  try {
    permission = await navigator.permissions.query({ name: 'window-management' as PermissionName })
  } catch {
    // The browser does not know it.
  }
}

/** As a page that is closed (tests). */
export function stopScreens(): void {
  scope?.stop()
  scope = null
  permission = null
}
