<script setup lang="ts">
import { computed, nextTick, ref, useTemplateRef, watch } from 'vue'
import { ApiError, connectMachine, type MachineId, restartTerminal, takeOverTerminal } from '../../api'
import { machineOf, machineReady } from '../../machines'
import { isOwnTerminal, readTerminals, replaceLaunched, terminalOf } from '../../terminals'
import { asTyped } from '../../terminal/clipboard'
import { useHeldCtrl } from '../../terminal/heldCtrl'
import { useKeyboardCover } from '../../terminal/keyboardCover'
import { useTypedCommand } from '../../terminal/typedCommand'
import { texts } from '../../texts'
import { showToast } from '../../toast'
import { touchPrimary } from '../../touch'
import { narrowScreen } from '../../workspace/layout'
import PhoneControls from './PhoneControls.vue'
import TerminalCorner from './TerminalCorner.vue'
import TerminalNotice from './TerminalNotice.vue'
import TerminalPanel, { type Key } from './TerminalPanel.vue'

const { machine, id } = defineProps<{ machine: MachineId; id: string }>()

const onTouch = touchPrimary()
const box = useTemplateRef<HTMLElement>('box')
const controls = useTemplateRef<InstanceType<typeof PhoneControls>>('controls')
const panel = useTemplateRef<InstanceType<typeof TerminalPanel>>('panel')
const terminal = computed(() => terminalOf(machine, id))
const isOwn = computed(() => terminal.value !== null && isOwnTerminal(terminal.value, machine))
const endReason = computed(() =>
  terminal.value?.state === 'ended' ? (terminal.value.endReason ?? 'exit') : panel.value?.ended,
)

interface Notice {
  kind: 'offline' | 'reconnecting' | 'ended' | 'elsewhere'
  text: string
  action?: { label: string; run(): Promise<void>; saysWhy(reason: string): string }
}

const asItIs = (reason: string) => reason

const notice = computed<Notice | null>(() => {
  if (panel.value?.link === 'offline') {
    const action = { label: texts.reconnect, run: reconnect, saysWhy: asItIs }
    const name = machineOf(machine)?.name ?? machine
    return { kind: 'offline', text: texts.terminalOffline(name), action }
  }
  if (panel.value?.link === 'reconnecting') {
    return { kind: 'reconnecting', text: texts.terminalReconnecting }
  }
  if (endReason.value) {
    const action = { label: texts.startNewShell, run: startAgain, saysWhy: asItIs }
    return { kind: 'ended', text: texts.terminalEnded[endReason.value], action }
  }
  if (isOwn.value === false && terminal.value) {
    const action = { label: texts.takeOver, run: takeOver, saysWhy: texts.couldntTakeOver }
    return { kind: 'elsewhere', text: texts.terminalElsewhere, action }
  }
  return null
})
const viewOnly = computed(() => notice.value !== null || isOwn.value !== true)
const canType = computed(() => panel.value?.connected === true && !viewOnly.value)

const { text: typed, clear: clearTyped } = useTypedCommand(machine, id)
const covered = useKeyboardCover(box)

function sendTyped(): void {
  if (!canType.value) return
  panel.value!.send(`${asTyped(typed.value)}\r`)
  clearTyped()
}

const send = (data: string) => panel.value?.send(data)
const { isHeld: isCtrlHeld, toggle: toggleCtrl } = useHeldCtrl(box, send)

function afterComposition(act: () => void): void {
  panel.value?.afterComposition(act)
}

function press(key: Key): void {
  afterComposition(() => panel.value?.press(key))
}

function interrupt(): void {
  afterComposition(() => send('\x03'))
}

function holdCtrl(): void {
  const composedWordIsSent = () => {}
  afterComposition(composedWordIsSent)
  toggleCtrl()
}
watch(canType, () => (isCtrlHeld.value = false))

const isDirect = ref(false)

async function switchTyping(): Promise<void> {
  isDirect.value = !isDirect.value
  await nextTick()
  if (isDirect.value) panel.value?.focus()
  else controls.value?.focus()
}

async function paste(): Promise<void> {
  let text: string
  try {
    text = await navigator.clipboard.readText()
  } catch {
    showToast(texts.cantReadClipboard)
    if (isDirect.value) afterComposition(switchTyping)
    return
  }
  afterComposition(() => void panel.value?.paste(text))
}

const isBusy = ref(false)
const error = ref('')
watch(
  () => notice.value?.kind,
  () => (error.value = ''),
)

const LIST_IS_OLD = ['TERMINAL_NOT_FOUND', 'TERMINAL_RUNNING', 'TERMINAL_ENDED']

async function act({ run, saysWhy }: NonNullable<Notice['action']>): Promise<void> {
  if (isBusy.value) return
  isBusy.value = true
  error.value = ''
  try {
    await run()
    await nextTick()
    if (!onTouch) panel.value?.focus()
  } catch (e) {
    if (!(e instanceof ApiError)) return
    if (LIST_IS_OLD.includes(e.code)) await readTerminals(machine)
    else error.value = saysWhy(e.message)
  } finally {
    isBusy.value = false
  }
}

function startAgain(): Promise<void> {
  return replaceLaunched(machine, id, () => restartTerminal(machine, id))
}

function takeOver(): Promise<void> {
  return replaceLaunched(machine, id, () => takeOverTerminal(machine, id))
}

function reconnectWhenReady(): void {
  if (machineReady(machine) && panel.value?.link === 'offline') panel.value.reconnect()
}

async function reconnect(): Promise<void> {
  await connectMachine(machine)
  reconnectWhenReady()
}

watch(() => machineReady(machine), reconnectWhenReady)
</script>

<template>
  <div
    ref="box"
    class="flex min-h-0 min-w-0 flex-1 flex-col"
    :style="{ paddingBottom: `${covered}px` }"
    data-test="terminal-tab"
  >
    <div class="relative flex min-h-0 min-w-0 flex-1 flex-col">
      <TerminalPanel
        ref="panel"
        :machine="machine"
        :id="id"
        :view-only="viewOnly"
        :typed-elsewhere="onTouch && !isDirect"
      />
      <TerminalCorner v-if="onTouch && !narrowScreen" :machine="machine" :id="id" />
      <TerminalNotice
        v-if="notice"
        :text="notice.text"
        :action="notice.action?.label"
        :busy="isBusy"
        :error="error"
        :data-kind="notice.kind"
        @act="notice.action && act(notice.action)"
      />
    </div>
    <PhoneControls
      v-if="onTouch"
      ref="controls"
      v-model="typed"
      :can-type="canType"
      :is-direct="isDirect"
      :is-ctrl-held="isCtrlHeld"
      @send="sendTyped"
      @press="press"
      @interrupt="interrupt"
      @hold-ctrl="holdCtrl"
      @paste="paste"
      @switch-typing="afterComposition(switchTyping)"
    />
  </div>
</template>
