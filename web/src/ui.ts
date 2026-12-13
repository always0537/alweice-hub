// What the layout shows over the pages: which dialog is open, and whether the narrow-screen
// drawer (the sidebar) is open. Any screen opens them through the functions here; App.vue mounts
// the dialogs and the drawer from this state.
import { reactive } from 'vue'

/** The dialog that is open; one at a time. */
export type UiDialog = 'none' | 'agentSettings' | 'newConversation' | 'passkeyPrompt' | 'devices'

export const ui = reactive({
  /** The narrow-screen drawer with the sidebar is open. */
  drawer: false,
  dialog: 'none' as UiDialog,
  /** What New conversation starts with: a working folder already filled in. */
  preset: null as { cwd: string } | null,
})

/** Opens Agent settings (in place of any other dialog). */
export function openAgentSettings(): void {
  ui.drawer = false
  ui.dialog = 'agentSettings'
  ui.preset = null
}

/** Opens New conversation, with the working folder of `preset` filled in when given. */
export function openNewConversation(preset?: { cwd: string }): void {
  ui.drawer = false
  ui.dialog = 'newConversation'
  ui.preset = preset ?? null
}

/** Opens the question after signing in: set up fingerprint unlock? (PRD-27) */
export function openPasskeyPrompt(): void {
  ui.drawer = false
  ui.dialog = 'passkeyPrompt'
  ui.preset = null
}

/** Opens the device list (PRD-27). */
export function openDevices(): void {
  ui.drawer = false
  ui.dialog = 'devices'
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
