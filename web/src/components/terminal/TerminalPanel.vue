<script lang="ts">
import type { Ref } from 'vue'

export type Key = 'Escape' | 'Tab' | 'ArrowUp' | 'ArrowDown' | 'ArrowLeft' | 'ArrowRight'

export interface TerminalPanel {
  send(data: string): void
  paste(text: string): Promise<void>
  focus(): void
  copySelection(): Promise<void>
  press(key: Key): void
  connected: Ref<boolean>
}

const ARROWS = { ArrowUp: 'A', ArrowDown: 'B', ArrowRight: 'C', ArrowLeft: 'D' }
const RESIZED_MS = 100
const COPY = { width: 80, height: 40, gap: 8 }
</script>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef, useTemplateRef, watch } from 'vue'
import type { MachineId, TerminalEndReason } from '../../api'
import { readTerminals } from '../../terminals'
import { asTyped, linesRunAtOnce, textOfAllowedCopy, withoutPasteEnd } from '../../terminal/clipboard'
import { terminalColors } from '../../terminal/colors'
import { isFocusOrMouseReport } from '../../terminal/input'
import { type Playback, playInto, type ScreenStart } from '../../terminal/playback'
import { type Link, openTerminalSocket, type TerminalSocket } from '../../terminal/socket'
import { followTouches } from '../../terminal/touches'
import { openXterm, type Size, type Xterm } from '../../terminal/xterm'
import { texts } from '../../texts'
import { useTheme } from '../../theme'
import { showToast } from '../../toast'
import { touchPrimary } from '../../touch'
import { copyText } from '../../useCopy'
import { useInCurrentPart } from '../../workspace/partContext'
import Btn from '../ui/Btn.vue'
import PasteQuestion from './PasteQuestion.vue'

const props = defineProps<{
  machine: MachineId
  id: string
  viewOnly: boolean
  typedElsewhere?: boolean
}>()

const onTouch = touchPrimary()
const box = useTemplateRef<HTMLElement>('box')
const scroller = useTemplateRef<HTMLElement>('scroller')
const host = useTemplateRef<HTMLElement>('host')
const socket = shallowRef<TerminalSocket | null>(null)
const link = computed<Link>(() => socket.value?.link.value ?? 'connecting')
const connected = computed(() => link.value === 'open')
const canType = computed(() => connected.value && !props.viewOnly)
const ended = ref<TerminalEndReason | null>(null)
const mine = ref(true)
let xterm: Xterm | null = null
let playback: Playback | null = null
let sentSize: Size | null = null
let linesBelow = 0
let hasScreen = false
let isGone = false

function roomNow(): Size | null {
  const { style } = scroller.value!
  style.overflow = 'hidden'
  const size = xterm!.measure()
  style.overflow = ''
  return size
}

function sendSize(claim: boolean): void {
  if (xterm === null) return
  const size = roomNow()
  if (size === null) return
  const isSent = sentSize?.cols === size.cols && sentSize.rows === size.rows
  if (isSent && ((hasScreen && mine.value) || !claim)) return
  sentSize = size
  socket.value?.size(size, claim)
}

function claimSize(): void {
  if (canType.value) sendSize(true)
}

function onOpened(): void {
  playback?.stop()
  playback = playInto(xterm!, {
    start: startScreen,
    end: endScreen,
    written: (bytes) => socket.value?.ack(bytes),
  })
  ended.value = null
  sentSize = null
  hasScreen = false
  sendSize(false)
  sendColors()
}

function startScreen(screen: ScreenStart): void {
  linesBelow = xterm!.linesBelow()
  mine.value = screen.mine
  hasScreen = true
  xterm!.startOver(screen)
}

function endScreen(): void {
  xterm!.showWithLinesBelow(linesBelow)
  if (!mine.value) void nextTick(showCursor)
}

function showCursor(): void {
  const el = scroller.value
  if (el) el.scrollTo({ top: xterm!.pixelsToCursorBottom() - el.clientHeight })
}

function sendColors(): void {
  const { fg, bg } = terminalColors()
  socket.value?.colors(fg, bg)
}

function onData(data: string, isFromWheel: boolean): void {
  if (isFocusOrMouseReport(data)) {
    if (!playback?.isDrawing()) socket.value?.input(data, false)
    return
  }
  if (!isFromWheel) claimSize()
  socket.value?.input(data, true)
}

function send(data: string): void {
  if (!canType.value) return
  xterm!.showWithLinesBelow(0)
  claimSize()
  socket.value!.input(data, true)
}

function press(key: Key): void {
  if (key === 'Escape') send('\x1b')
  else if (key === 'Tab') send('\t')
  else send(`\x1b${xterm?.hasApplicationCursorKeys() ? 'O' : '['}${ARROWS[key]}`)
}

const question = shallowRef<{ lines: number; answer(isYes: boolean): void } | null>(null)

function askToRun(lines: number): Promise<boolean> {
  question.value?.answer(false)
  return new Promise((resolve) => {
    question.value = {
      lines,
      answer(isYes) {
        question.value = null
        resolve(isYes)
      },
    }
  })
}

async function paste(text: string): Promise<void> {
  if (!canType.value || text === '') return
  const pasted = asTyped(withoutPasteEnd(text))
  if (xterm!.hasBracketedPaste()) {
    send(`\x1b[200~${pasted}\x1b[201~`)
    return
  }
  const lines = linesRunAtOnce(pasted)
  if (lines === 0 || (await askToRun(lines))) send(pasted)
}

function onPaste(e: ClipboardEvent): void {
  e.preventDefault()
  e.stopPropagation()
  void paste(e.clipboardData?.getData('text/plain') ?? '')
}

async function copy(text: string): Promise<boolean> {
  const isCopied = await copyText(text)
  if (!isCopied) showToast(texts.copyFailed)
  return isCopied
}

async function copySelection(): Promise<void> {
  const text = xterm?.selection() ?? ''
  if (text !== '' && (await copy(text))) xterm?.clearSelection()
}

const copyPlace = shallowRef<{ left: string; top: string } | null>(null)

function placeCopy(): void {
  const selected = onTouch ? xterm?.selectionBox() : null
  if (!selected) {
    copyPlace.value = null
    return
  }
  const { width, height, gap } = COPY
  const room = box.value!.getBoundingClientRect()
  const above = selected.top - gap - height
  const top = above >= room.top ? above : Math.min(selected.bottom + gap, room.bottom - height - gap)
  const left = Math.max(room.left + gap, Math.min(selected.left, room.right - width - gap))
  copyPlace.value = { left: `${left}px`, top: `${top}px` }
}

function isSelectionLeft(): boolean {
  if (xterm === null || xterm.selection() === '') return false
  xterm.clearSelection()
  return true
}

let leaveTouches = () => {}

function scrollBy(right: number, down: number): void {
  let rest = down
  if (!mine.value) {
    const el = scroller.value!
    const before = el.scrollTop
    el.scrollLeft += right
    el.scrollTop += down
    rest -= el.scrollTop - before
  }
  xterm?.scrollBy(rest)
}

function onProgramCopies(data: string): void {
  if (playback?.isDrawing() || !document.hasFocus()) return
  const text = textOfAllowedCopy(data)
  if (text !== null) void copy(text)
}

function afterComposition(act: () => void): void {
  xterm?.afterComposition(() => {
    if (!isGone) act()
  })
}

const focus = () => xterm?.focus()

const inCurrentPart = useInCurrentPart()
let content: HTMLElement | null = null

function takeFocus(): void {
  if (!onTouch) focus()
}

function takeFocusIfHere(): void {
  const at = document.activeElement
  const isHere = at === null || at === document.body || content?.contains(at)
  if (inCurrentPart.value && isHere) takeFocus()
}

let resized: ReturnType<typeof setTimeout> | undefined
const resizer = new ResizeObserver(() => {
  clearTimeout(resized)
  resized = setTimeout(() => {
    sendSize(false)
    if (!mine.value && onTouch) showCursor()
  }, RESIZED_MS)
})

watch(canType, (is) => xterm?.setReadOnly(!is))
watch(
  () => props.typedElsewhere,
  (is) => xterm?.setFocusable(!is),
)
watch(useTheme(), () => {
  xterm?.setColors(terminalColors())
  sendColors()
})

onMounted(async () => {
  const opened = await openXterm(host.value!, {
    data: onData,
    copyKey: () => void copySelection(),
    programCopies: onProgramCopies,
    selectionMoved: placeCopy,
  })
  if (isGone) {
    opened.dispose()
    return
  }
  xterm = opened
  xterm.setFocusable(!props.typedElsewhere)
  socket.value = openTerminalSocket(props.machine, props.id, {
    opened: onOpened,
    screen: (screen) => playback?.start(screen),
    output: (data) => playback?.output(data),
    screenEnd: () => playback?.end(),
    ended: (reason) => (ended.value = reason),
    removed: () => readTerminals(props.machine),
  })
  resizer.observe(box.value!)
  if (onTouch) {
    leaveTouches = followTouches(box.value!, {
      hold: (x, y) => opened.selectWordAt(x, y),
      drag: (x, y) => opened.selectTo(x, y),
      scroll: scrollBy,
      isTapTaken: isSelectionLeft,
    })
  }
  content = box.value!.closest('[data-part-content]')
  content?.addEventListener('focus', takeFocus)
  takeFocusIfHere()
})

onBeforeUnmount(() => {
  isGone = true
  question.value?.answer(false)
  clearTimeout(resized)
  resizer.disconnect()
  leaveTouches()
  content?.removeEventListener('focus', takeFocus)
  playback?.stop()
  socket.value?.close()
  xterm?.dispose()
})

const reconnect = () => socket.value?.reconnect()

defineExpose<
  TerminalPanel & { 
    link: Ref<Link>
    ended: Ref<TerminalEndReason | null>
    reconnect(): void
    afterComposition(act: () => void): void
  }
>({ send, paste, focus, copySelection, press, connected, link, ended, reconnect, afterComposition })
</script>

<template>
  <section
    ref="box"
    class="min-h-0 min-w-0 flex-1 overflow-hidden bg-code p-2"
    :class="onTouch && 'touch-none'"
    :aria-label="texts.terminal"
    data-test="terminal-panel"
    @click="claimSize"
    @paste.capture="onPaste"
  >
    <div ref="scroller" class="scroll-thin size-full" :class="mine ? 'overflow-hidden' : 'overflow-auto'">
      <div ref="host" class="size-full" :class="mine ? '' : 'terminal-wide'" />
    </div>
  </section>
  <Btn
    v-if="copyPlace"
    class="fixed z-10 h-10! w-20 justify-center shadow-md"
    :style="copyPlace"
    data-test="terminal-copy"
    @pointerdown.prevent
    @mousedown.prevent
    @click="copySelection"
  >
    {{ texts.copy }}
  </Btn>
  <PasteQuestion v-if="question" :lines="question.lines" @answer="question.answer" />
</template>
