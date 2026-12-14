// What the layout shows over the pages: which dialog is open, and whether the narrow-screen
// drawer (the sidebar) is open. Any screen opens them through the functions here; App.vue mounts
// the dialogs and the drawer from this state.
import { reactive } from 'vue'
import type { MachineId } from './api'

/** The dialog that is open; one at a time. */
export type UiDialog = 'none' | 'agentSettings' | 'newConversation' | 'passkeyPrompt' | 'devices'

export const ui = reactive({
  /** The narrow-screen drawer with the sidebar is open. */
  drawer: false,
  dialog: 'none' as UiDialog,
  /** What New conversation starts with: a working folder already filled in. */
  preset: null as { cwd: string } | null,
  /** The machine Agent settings and New conversation are about (PRD-33). */
  machine: 'local' as MachineId,
})

/** Opens Agent settings of machine `m` (in place of any other dialog). */
export function openAgentSettings(m: MachineId = 'local'): void {
  ui.drawer = false
  ui.dialog = 'agentSettings'
  ui.preset = null
  ui.machine = m
}

/**
 * Opens New conversation on the machine of `preset` (this one unless given), with its working
 * folder filled in when given.
 */
export function openNewConversation(preset?: { cwd?: string; machine?: MachineId }): void {
  ui.drawer = false
  ui.dialog = 'newConversation'
  ui.preset = preset?.cwd === undefined ? null : { cwd: preset.cwd }
  ui.machine = preset?.machine ?? 'local'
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
  ui.machine = 'local'
}

/** Opens or closes the narrow-screen drawer. */
export function setDrawer(open: boolean): void {
  ui.drawer = open
}
