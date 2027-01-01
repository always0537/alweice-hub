import { reactive } from 'vue'
import type { MachineId } from './api'

export type UiDialog =
  | 'none'
  | 'settings'
  | 'newConversation'
  | 'passkeyPrompt'
  | 'projectPlugins'
  | 'schedule'

export type SettingsSection =
  | 'thisDevice'
  | 'agents'
  | 'systemPrompt'
  | 'plugins'
  | 'services'
  | 'variables'
  | 'machines'
  | 'devices'

export interface MachinesOpts {
  machine?: MachineId
  action?: 'password' | 'redeploy' | 'accept_host_key' | 'trust_build' | 'add'
}

export interface NewPreset {
  cwd?: string
  terminal?: boolean
}

export const ui = reactive({
  drawer: false,
  rightDrawer: false,
  dialog: 'none' as UiDialog,
  section: 'thisDevice' as SettingsSection,
  preset: null as NewPreset | null,
  machine: 'local' as MachineId,
  session: null as string | null,
  schedule: null as string | null,
  query: '',
  inputFocus: null as string | null,
  machinesOpts: null as MachinesOpts | null,
})

export function openSettings(section: SettingsSection = 'thisDevice'): void {
  ui.drawer = false
  ui.dialog = 'settings'
  ui.section = section
  ui.preset = null
  ui.machine = 'local'
  ui.machinesOpts = null
}

export function openAgentSettings(m: MachineId = 'local'): void {
  openSettings('agents')
  ui.machine = m
}

export function openNewConversation({
  machine = 'local',
  ...preset
}: NewPreset & { machine?: MachineId } = {}): void {
  ui.drawer = false
  ui.dialog = 'newConversation'
  ui.preset = preset.cwd === undefined && !preset.terminal ? null : preset
  ui.machine = machine
}

export function openPasskeyPrompt(): void {
  ui.drawer = false
  ui.dialog = 'passkeyPrompt'
  ui.preset = null
}

export function openMachines(opts?: MachinesOpts): void {
  openSettings('machines')
  ui.machinesOpts = opts ? { ...opts } : null
}

export function openPlugins(m: MachineId = 'local'): void {
  openSettings('plugins')
  ui.machine = m
}

export function openProjectPlugins(m: MachineId, id: string, query = ''): void {
  ui.drawer = false
  ui.dialog = 'projectPlugins'
  ui.preset = null
  ui.machine = m
  ui.session = id
  ui.query = query
  ui.inputFocus = `${m}/${id}`
}

export function openSchedule(id: string): void {
  ui.dialog = 'schedule'
  ui.schedule = id
  ui.preset = null
}

export function closeDialog(): void {
  ui.dialog = 'none'
  ui.section = 'thisDevice'
  ui.preset = null
  ui.machine = 'local'
  ui.session = null
  ui.schedule = null
  ui.query = ''
  ui.machinesOpts = null
}

export function setDrawer(open: boolean): void {
  ui.drawer = open
  if (open) ui.rightDrawer = false
}

export function setRightDrawer(open: boolean): void {
  ui.rightDrawer = open
  if (open) ui.drawer = false
}
