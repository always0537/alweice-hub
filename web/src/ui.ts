// What the layout shows over the pages: which dialog is open, and whether a narrow-screen
// drawer is open: the sidebar's on the left or the files panel's on the right (PRD-37), never
// both. Any screen opens them through the functions here; App.vue mounts
// the dialogs and the drawer from this state.
import { reactive } from 'vue'
import type { MachineId } from './api'

/** The dialog that is open; one at a time. */
export type UiDialog =
  | 'none'
  | 'agentSettings'
  | 'newConversation'
  | 'passkeyPrompt'
  | 'devices'
  | 'machines'
  | 'plugins'
  | 'projectPlugins'

/** Where the machines dialog opens (PRD-33): at a machine's fix, or at adding one. */
export interface MachinesOpts {
  machine?: MachineId
  action?: 'password' | 'redeploy' | 'accept_host_key' | 'trust_build' | 'add'
}

export const ui = reactive({
  /** The narrow-screen drawer with the sidebar is open. */
  drawer: false,
  /** The narrow-screen drawer with the files panel is open (PRD-37). */
  rightDrawer: false,
  dialog: 'none' as UiDialog,
  /** What New conversation starts with: a working folder already filled in. */
  preset: null as { cwd: string } | null,
  /** The machine Agent settings, New conversation (PRD-33) and both plugins dialogs are about. */
  machine: 'local' as MachineId,
  /** The conversation whose project's plugins are shown (PRD-54). */
  session: null as string | null,
  /** What is searched for among them. */
  query: '',
  /**
   * The conversation (`<machine>/<id>`) that takes the focus once no dialog is open: in its field,
   * or on Resume when it has ended.
   */
  inputFocus: null as string | null,
  /** Where the machines dialog opens; `null` at its list. */
  machinesOpts: null as MachinesOpts | null,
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

/** Opens the machines dialog (PRD-33), at `opts`' machine and fix, or at adding one. */
export function openMachines(opts?: MachinesOpts): void {
  ui.drawer = false
  ui.dialog = 'machines'
  ui.preset = null
  // A new object each time: a dialog already open goes to it again.
  ui.machinesOpts = opts ? { ...opts } : null
}

/** Opens the plugins of machine `m` (PRD-53). */
export function openPlugins(m: MachineId = 'local'): void {
  ui.drawer = false
  ui.dialog = 'plugins'
  ui.preset = null
  ui.machine = m
}

/**
 * Opens the plugins of the project conversation `id` of machine `m` works in (PRD-54), searched
 * for `query`. Once closed, the conversation has the focus.
 */
export function openProjectPlugins(m: MachineId, id: string, query = ''): void {
  ui.drawer = false
  ui.dialog = 'projectPlugins'
  ui.preset = null
  ui.machine = m
  ui.session = id
  ui.query = query
  ui.inputFocus = `${m}/${id}`
}

/** Closes whichever dialog is open. */
export function closeDialog(): void {
  ui.dialog = 'none'
  ui.preset = null
  ui.machine = 'local'
  ui.session = null
  ui.query = ''
  ui.machinesOpts = null
}

/** Opens or closes the narrow-screen drawer with the sidebar; opening it closes the other. */
export function setDrawer(open: boolean): void {
  ui.drawer = open
  if (open) ui.rightDrawer = false
}

/** Opens or closes the narrow-screen drawer with the files panel; opening it closes the other. */
export function setRightDrawer(open: boolean): void {
  ui.rightDrawer = open
  if (open) ui.drawer = false
}
