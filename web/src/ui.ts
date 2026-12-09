// What the layout shows over the pages: which dialog is open, and whether the narrow-screen
// drawer (the sidebar) is open. Any screen opens them through the functions here; App.vue mounts
// the dialogs and the drawer from this state.
import { reactive } from 'vue'
import type { Router } from 'vue-router'

/**
 * The dialog that is open. `addExisting` is the old Add existing dialog, which has no other way
 * in until PRD07-S5 merges it into New conversation and removes this value.
 */
export type UiDialog = 'none' | 'agentSettings' | 'newConversation' | 'addExisting'

export const ui = reactive({
  /** The narrow-screen drawer with the sidebar is open. */
  drawer: false,
  dialog: 'none' as UiDialog,
  /** What New conversation starts with: a working folder already filled in. */
  preset: null as { cwd: string } | null,
})

// Given by App.vue when it is set up: a plain module cannot use useRouter().
let router: Router | null = null

/** Lets the functions here change the address. App.vue calls it once. */
export function setUiRouter(r: Router): void {
  router = r
}

/** Opens Agent settings. For now that is the old agent page; PRD07-S5 makes it a dialog. */
export function openAgentSettings(): void {
  ui.drawer = false
  void router?.push('/agents')
}

/** Opens New conversation, with the working folder of `preset` filled in when given. */
export function openNewConversation(preset?: { cwd: string }): void {
  ui.drawer = false
  ui.dialog = 'newConversation'
  ui.preset = preset ?? null
}

/** Opens the old Add existing dialog. PRD07-S5 removes it with the dialog. */
export function openAddExisting(): void {
  ui.drawer = false
  ui.dialog = 'addExisting'
  ui.preset = null
}

/** Closes whichever dialog is open. */
export function closeDialog(): void {
  ui.dialog = 'none'
  ui.preset = null
}

/** Opens or closes the narrow-screen drawer. */
export function setDrawer(open: boolean): void {
  ui.drawer = open
}
