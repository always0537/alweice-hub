// The main file list pinned (PRD-43 I6): it stays where it is while the user goes between
// conversations, and where the user moves it is kept for none of them. Only the user pins and
// unpins; the one exception is its machine being removed (panel.ts).
import { readonly, ref, type Ref } from 'vue'
import { dropFirstPlace, followCurrent } from './panel'
import { panes } from './panes'

const on = ref(false)
export const pinned: Readonly<Ref<boolean>> = readonly(on)

/** Pins the main list where it is; nothing while that is not known yet. */
export function pinMain(): void {
  if (panes.main.location === null) return
  dropFirstPlace()
  on.value = true
}

/** Lets the main list follow again, from where the current conversation has it. */
export function unpinMain(): void {
  if (!on.value) return
  on.value = false
  followCurrent()
}

/** Only the state, moving nothing: the page loaded, signed out, or the list's machine removed. */
export function setPinned(to: boolean): void {
  on.value = to
}
