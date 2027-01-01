<script setup lang="ts">
import {
  computed,
  nextTick,
  onBeforeUnmount,
  provide,
  reactive,
  ref,
  shallowReactive,
  shallowRef,
  toRaw,
  useTemplateRef,
  watch,
} from 'vue'
import {
  ApiError,
  cancelQueued,
  endSession,
  interruptSession,
  sendCommand,
  sendNow,
  sendPrompt,
  setEffort,
  setMode,
  setModel,
  type CommandSpec,
  type ItemsView,
  type MachineId,
  type QueuedPrompt,
} from '../../api'
import { parseCommand, parseWebCommand, PLUGINS, RELOAD, useCommands } from '../../commands'
import {
  markShown,
  openConversation,
  peekConversation,
  refreshConversation,
  releaseConversation,
  type CachedConversation,
  type ConversationUi,
} from '../../conversations'
import { compactionBusy } from '../../conversation'
import {
  clearDraft,
  DRAFT_SAVE_MS,
  loadDraft,
  onDraftsNeeded,
  saveDraft,
  withoutSent,
} from '../../draft'
import {
  eventsState,
  onMachineResync,
  onResync,
  onSessionEvent,
  type SessionEvent,
} from '../../events'
import { carriesRows, type Dragged, droppedRows, endDragging } from '../../files/dragging'
import { conversationPathsKey } from '../../files/pathLinks'
import { withFiles } from '../../messageFiles'
import { addFiles, pendingFiles, removeFiles } from '../../pendingFiles'
import {
  addPictures,
  MAX_PICTURES,
  pendingPictures,
  picturesGone,
  removePictures,
  retryPicture,
  takesPictures,
} from '../../pendingPictures'
import { keepRequestDrafts } from '../../requestDrafts'
import { restartBlock, restartSession, restartState, takeNoteBelow } from '../../restart'
import { resumeState, startResume } from '../../resume'
import { returnLines } from '../../returnNotes'
import { session } from '../../session'
import {
  isOwn,
  machineBlock,
  removeSessions,
  sessionsOf,
  workersOf,
} from '../../sessions'
import { takeOverConversation, whyNotTaken } from '../../takeOver'
import { texts } from '../../texts'
import { touchPrimary } from '../../touch'
import { openProjectPlugins, ui } from '../../ui'
import { partKey, useInCurrentPart } from '../../workspace/partContext'
import type { PartId } from '../../workspace/tabs'
import ExtraUsageNotice from '../ui/ExtraUsageNotice.vue'
import Icon from '../ui/Icon.vue'
import BackgroundDock from './BackgroundDock.vue'
import ChangedFiles from './ChangedFiles.vue'
import Composer from './Composer.vue'
import EndedBar from './EndedBar.vue'
import FindBar from './FindBar.vue'
import { foldControlKey, type FoldControl } from './fold'
import { handedOf, leadKey, requestKey } from './handed'
import HandedCard from './HandedCard.vue'
import MoreMenu from './MoreMenu.vue'
import QueuedItem from './QueuedItem.vue'
import RequestCard from './RequestCard.vue'
import ReturningBar from './ReturningBar.vue'
import TakeOverBar from './TakeOverBar.vue'
import { backToBlock, topBlock, type TopBlock } from './place'
import { isScrolledUp, pictureScrollKey } from './scroll'
import { STOP_WAIT_MS } from './stop'
import TaskDock from './TaskDock.vue'
import { todoState, todoStateKey } from './todos'
import TurnBlock from './TurnBlock.vue'
import { machineKey } from './machine'
import { layoutTurns } from './turns'
import { useEarlier } from './useEarlier'
import { useProgressiveBlocks } from './useProgressiveBlocks'

const props = defineProps<{ machine: MachineId; id: string; part: PartId }>()
const id = computed(() => props.id)
const machine = computed(() => props.machine)
provide(machineKey, machine)
provide(leadKey, id)
provide(
  partKey,
  computed(() => props.part),
)
const inCurrentPart = useInCurrentPart()
const shownKey = computed(() => `${machine.value}/${id.value}`)
const current = computed(
  () => sessionsOf(machine.value).sessions?.find((s) => s.id === id.value) ?? null,
)
provide(
  conversationPathsKey,
  computed(() => ({ machine: machine.value, cwd: current.value?.cwd ?? null })),
)
const returning = computed(() => current.value?.returning === true)
const live = computed(
  () => current.value !== null && current.value.state !== 'ended' && !returning.value,
)
const own = computed(() => (current.value ? isOwn(current.value, machine.value) : null))
const talks = computed(() => live.value && own.value === true)
const viewOnly = computed(() => live.value && !talks.value)
const startingHere = computed(() => resumeState(machine.value, id.value).resuming)
const elsewhere = computed(() => live.value && own.value === false && !startingHere.value)
const machineIs = computed(() => machineBlock(machine.value))
const readOnly = computed(() => machineIs.value !== null)
const readOnlyText = computed(() => {
  if (machineIs.value === 'updating') return texts.machineUpdatingComposer
  return machineIs.value === 'offline'
    ? texts.machineOfflineComposer
    : texts.machineIncompatibleComposer
})
const unreadableText = computed(() =>
  machineIs.value === 'offline' ? texts.machineOfflineConversation : readOnlyText.value,
)
const entry = shallowRef<CachedConversation | null>(null)
const view = computed(() => (entry.value?.status === 'ready' ? entry.value.view : null))
const resumedNotice = ref<{ id: string; after: number } | null>(null)

const stopEvents = onSessionEvent((e) => {
  if (e.machine === machine.value && e.session === id.value && e.type === 'session.turn_ended') {
    stopDone()
  }
  followSent(e)
})
const stopResync = onResync(() => {
  if (machine.value === 'local') resumedNotice.value = null
})
const stopMachineResync = onMachineResync((m) => {
  if (m === machine.value) resumedNotice.value = null
})

function resetPage() {
  text.value = ''
  sendError.value = ''
  leftOut.value = false
  notAdded.value = []
  switchError.value = ''
  endError.value = ''
  takeOverError.value = ''
  sendNowError.value = null
  sendNowFocus = null
  resumedNotice.value = null
  stopDone()
}

const empty = computed(
  () =>
    view.value !== null &&
    !view.value.unavailable &&
    view.value.items.length === 0 &&
    view.value.queued.length === 0 &&
    view.value.pending.length === 0,
)
const turnRunning = computed(() => live.value && view.value !== null && view.value.turnRunning)
const compacting = computed(
  () =>
    view.value !== null &&
    view.value.items.some((i) => i.type === 'compaction' && i.state === 'pending'),
)

const blocks = computed(() =>
  view.value ? layoutTurns({ items: view.value.items, running: turnRunning.value }) : [],
)
const todos = computed(() => todoState(view.value?.items ?? []))
provide(todoStateKey, todos)

const streamingIndex = computed(() =>
  turnRunning.value && view.value ? view.value.items.length - 1 : null,
)

const openGroups = reactive(new Set<number>())
const thinkingLater = reactive(new Set<number>())

function toggleGroup(key: number) {
  if (openGroups.has(key)) openGroups.delete(key)
  else openGroups.add(key)
}

const foldControl: FoldControl = {
  async reveal(index) {
    await progressive.ensureIndex(index)
    for (const block of blocks.value) {
      const group = block.entries.find((e) => e.type === 'group' && e.indexes.includes(index))
      if (group?.type === 'group') {
        openGroups.add(group.key)
        break
      }
    }
    await nextTick()
  },
  elementOf(index) {
    return scroller.value?.querySelector<HTMLElement>(`[data-index="${index}"]`) ?? null
  },
}
provide(foldControlKey, foldControl)

const composer = useTemplateRef('composer')
const text = ref('')
let focusDraft = false
let typedFor: string | null = null
let keptText = ''
let saveTimer: ReturnType<typeof setTimeout> | undefined
function flushDraft() {
  clearTimeout(saveTimer)
  saveTimer = undefined
  if (typedFor === null || !session.signedIn || text.value === keptText) return
  saveDraft(typedFor, text.value)
  keptText = text.value
}
watch(text, () => {
  if (typedFor === null) return
  clearTimeout(saveTimer)
  saveTimer = setTimeout(flushDraft, DRAFT_SAVE_MS)
})
window.addEventListener('pagehide', flushDraft)
const stopDraftsNeeded = onDraftsNeeded(flushDraft)
const sending = ref(false)
const sendError = ref('')
const { commands, load } = useCommands(() => machine.value)
const canSend = computed(
  () =>
    !sending.value &&
    (text.value.trim() !== '' || pictures.value.length + files.value.length > 0) &&
    pictures.value.every((p) => p.state === 'ready'),
)

const pictures = computed(() => pendingPictures(shownKey.value))
const files = computed(() => pendingFiles(shownKey.value))

watch(
  () => view.value?.pending.map((r) => r.requestId),
  (open) => {
    if (open) keepRequestDrafts(shownKey.value, open)
  },
  { immediate: true },
)

const workers = computed(() => workersOf(id.value))
const openRequests = computed(() =>
  workers.value.map(({ machine, session }) => ({
    conversation: `${machine}/${session.id}`,
    requests: (session.state === 'ended' ? [] : session.asks)
      .filter((ask) => ask.outcome === null)
      .map((ask) => ask.requestId),
  })),
)
const handed = computed(() =>
  workers.value
    .flatMap((worker) =>
      worker.session.asks
        .filter((ask) => ask.by === 'lead')
        .map((ask) => handedOf(worker, ask, ask.note)),
    )
    .filter((card) => card.result === null),
)
watch(
  openRequests,
  (now) => {
    for (const { conversation, requests } of now) keepRequestDrafts(conversation, requests)
  },
  { immediate: true },
)

function waitsForLead(requestId: string): boolean {
  const ask = current.value?.asks.find((a) => a.requestId === requestId)
  return ask?.to === 'lead' && ask.outcome === null
}

const writable = computed(() => view.value !== null && talks.value && !readOnly.value)
const picturesTaken = computed(() => writable.value && takesPictures(machine.value))
const leftOut = ref(false)

const notAdded = ref<string[]>([])

function addFromComputer(added: File[]) {
  notAdded.value = []
  leftOut.value = addPictures(shownKey.value, machine.value, added)
}

const PICTURE_NAME = /\.(?:png|jpe?g|gif|webp)$/i

function addRows({ machine: from, paths, dirs = [] }: Dragged) {
  const all = paths.filter((path) => !dirs.includes(path))
  const isPicture = (path: string) => picturesTaken.value && PICTURE_NAME.test(path)
  const shownAs = all.filter(isPicture).map((path) => ({ machine: from, path }))
  const named = all.filter((path) => !isPicture(path))
  leftOut.value = addPictures(shownKey.value, machine.value, shownAs)
  const here = from === machine.value
  if (here) addFiles(shownKey.value, machine.value, named)
  notAdded.value = [
    ...(dirs.length > 0 ? [texts.foldersNotAdded] : []),
    ...(!here && named.length > 0 ? [texts.otherMachineNotAdded] : []),
  ]
}

watch(
  () => [pictures.value.length, files.value.length] as const,
  ([shownAs, named]) => {
    if (shownAs < MAX_PICTURES) leftOut.value = false
    if (shownAs + named === 0 && sendError.value === texts.removePicturesFirst) sendError.value = ''
  },
)

const dropping = ref<'files' | 'rows' | null>(null)

function dragKind(e: DragEvent): 'files' | 'rows' | null {
  if (writable.value && carriesRows(e)) return 'rows'
  return picturesTaken.value && e.dataTransfer?.types.includes('Files') ? 'files' : null
}

function onDragOver(e: DragEvent) {
  const kind = dragKind(e)
  if (!kind) return
  e.preventDefault()
  e.dataTransfer!.dropEffect = 'copy'
  dropping.value = kind
}

function onDragLeave(e: DragEvent) {
  const to = e.relatedTarget
  if (!(to instanceof Node && root.value?.contains(to))) dropping.value = null
}

function onDrop(e: DragEvent) {
  dropping.value = null
  const kind = dragKind(e)
  if (!kind) return
  e.preventDefault()
  if (kind === 'files') {
    addFromComputer([...e.dataTransfer!.files])
  } else {
    endDragging()
    const rows = droppedRows(e)
    if (rows) addRows(rows)
  }
  if (!touchPrimary()) composer.value?.focus()
}

const sentHere = new Set<string>()
const refusedEarly = new Map<string, string>()

function followSent(e: SessionEvent) {
  const conversation = `${e.machine}/${e.session}`
  const key = `${conversation}/${e.data?.queueId}`
  if (e.type === 'session.user_message') {
    sentHere.delete(key)
  } else if (e.type === 'session.prompt_dropped') {
    const reason: string | undefined = e.data.reason
    if (sentHere.delete(key)) showRefusal(conversation, reason)
    else if (sending.value && reason) refusedEarly.set(key, reason)
  } else if (e.type === 'session.updated' && e.data.state === 'ended') {
    for (const sent of sentHere) if (sent.startsWith(`${conversation}/`)) sentHere.delete(sent)
  }
}

function showRefusal(conversation: string, reason: string | undefined) {
  if (reason && conversation === shownKey.value) sendError.value = reason
}

function runHere(command: { name: string; args?: string }) {
  if (command.name === RELOAD) return void reload(command.args)
  if (command.name !== PLUGINS) return
  emptyField()
  openProjectPlugins(machine.value, id.value, command.args)
}

function emptyField() {
  sendError.value = ''
  notAdded.value = []
  clearDraft(shownKey.value)
  text.value = ''
}

async function reload(args: string | undefined) {
  const m = machine.value
  const sessionId = id.value
  const at = shownKey.value
  if (args !== undefined) {
    sendError.value = texts.removeTextAfterReload
    return
  }
  const restart = restartState(m, sessionId)
  if (restart.restarting) return
  const block = restartBlock(m, sessionId)
  if (block !== null) {
    sendError.value = block === 'loading' ? texts.cantReloadNow : texts.restartBlock[block]
    return
  }
  emptyField()
  await restartSession(m, sessionId)
  if (restart.error !== '' && at === shownKey.value && live.value) sendError.value = restart.error
}

async function send() {
  if (!canSend.value) return
  const added = [...pictures.value]
  const named = [...files.value]
  const hasMore = added.length + named.length > 0
  const here = parseWebCommand(text.value, commands.value)
  if (!hasMore && here) return runHere(here)
  resumedNotice.value = null
  const sessionId = id.value
  const m = machine.value
  const at = shownKey.value
  sending.value = true
  sendError.value = ''
  const typed = text.value
  let sent = added
  let sentFiles = named
  try {
    const list = typed.startsWith('/') ? (commands.value ?? (await load())) : null
    const command = parseCommand(typed, list)
    if (command && hasMore) {
      if (at === shownKey.value) sendError.value = texts.removePicturesFirst
      return
    }
    if (parseWebCommand(typed, list)) {
      if (command && at === shownKey.value) runHere(command)
      return
    }
    if (command) {
      await sendCommand(sessionId, command, m)
    } else {
      sent = added.filter((p) => pendingPictures(at).includes(p))
      sentFiles = named.filter((path) => pendingFiles(at).includes(path))
      const words = typed.trim() === '' ? '' : typed
      const ids = [...new Set(sent.map((p) => p.id!))]
      const key = `${at}/${await sendPrompt(sessionId, withFiles(words, sentFiles), m, ids)}`
      if (refusedEarly.has(key)) showRefusal(at, refusedEarly.get(key))
      else sentHere.add(key)
    }
    const unsent = withoutSent(typed, at === shownKey.value ? text.value : (loadDraft(at) ?? ''))
    if (session.signedIn) saveDraft(at, unsent)
    removePictures(at, sent)
    removeFiles(at, sentFiles)
    if (at === shownKey.value) {
      text.value = unsent
      notAdded.value = []
    }
  } catch (e) {
    if (e instanceof ApiError && e.code === 'PICTURE_GONE') picturesGone(sent)
    if (e instanceof ApiError && at === shownKey.value) sendError.value = e.message
  } finally {
    sending.value = false
    refusedEarly.clear()
  }
}

const earlier = useEarlier({
  machine,
  current,
  shownKey,
  text,
  commands,
  writable,
  error: sendError,
})

function pickEarlier(id: string) {
  if (pictures.value.length + files.value.length > 0) sendError.value = texts.removePicturesFirst
  else void earlier.pick(id)
}

function specOf(q: QueuedPrompt): CommandSpec | null {
  const name = q.command?.name
  if (name === undefined) return null
  return commands.value?.find((c) => c.name === name) ?? null
}

function cancel(q: QueuedPrompt) {
  cancelQueued(id.value, q.queueId, machine.value).catch(() => {})
  focusAfterWait()
}

const sendNowPressed = reactive(new Set<string>())
const sendingNow = computed(
  () => view.value?.sendingNow === true || sendNowPressed.has(shownKey.value),
)
const sendNowError = ref<{ queueId: string; message: string } | null>(null)
const sendNowIds = computed(() => {
  const v = view.value
  if (!v?.canSendNow || !talks.value || readOnly.value || compacting.value) return []
  return v.queued.filter((q) => !q.command && !q.deferred).map((q) => q.queueId)
})

async function pressSendNow(queueId: string) {
  if (sendingNow.value) return
  const at = shownKey.value
  sendNowError.value = null
  sendNowPressed.add(at)
  try {
    await sendNow(id.value, machine.value)
  } catch (e) {
    if (e instanceof ApiError && at === shownKey.value) {
      sendNowError.value = { queueId, message: e.message }
    }
  } finally {
    sendNowPressed.delete(at)
  }
}

watch(
  () => {
    const failed = sendNowError.value?.queueId
    return (
      failed !== undefined &&
      !view.value?.queued.some((q) => q.queueId === failed && !q.deferred)
    )
  },
  (over) => {
    if (over) sendNowError.value = null
  },
)

// Some browsers take the focus from a disabled button: the page's focus alone does not tell.
let sendNowFocus: { queueId: string; button: HTMLButtonElement } | null = null

function onSendNowFocus(queueId: string, button: HTMLButtonElement | null) {
  if (button) sendNowFocus = { queueId, button }
  else if (sendNowFocus?.queueId === queueId) sendNowFocus = null
}

watch(sendNowIds, (ids) => {
  if (sendNowFocus === null || ids.includes(sendNowFocus.queueId)) return
  const { button } = sendNowFocus
  sendNowFocus = null
  const at = document.activeElement
  if (at !== null && at !== document.body && at !== button) return
  if (!touchPrimary() && inCurrentPart.value) composer.value?.focus()
})

let focusedCard: string | null = null

const cardOf = (el: EventTarget | null): string | null =>
  (el instanceof Element && el.closest<HTMLElement>('[data-handed]')?.dataset.handed) || null

function onCardFocusOut(e: FocusEvent) {
  const el = e.target as HTMLElement
  if (!el.matches(':disabled') && document.activeElement !== el) focusedCard = null
}

watch(
  () => openRequests.value.flatMap((w) => w.requests.map((r) => requestKey(w.conversation, r))),
  (open) => {
    if (focusedCard === null || open.includes(focusedCard)) return
    const at = document.activeElement
    const isInCard = cardOf(at) === focusedCard
    focusedCard = null
    if (!isInCard && at !== null && at !== document.body) return
    if (!touchPrimary() && inCurrentPart.value) composer.value?.focus()
  },
)

function isFocusHere(): boolean {
  const at = document.activeElement
  const content = root.value?.closest('[data-part-content]') ?? root.value
  return at === null || at === document.body || (content?.contains(at) ?? false)
}

function focusAfterWait() {
  if (isFocusHere()) composer.value?.focus()
}

function focusOnWide() {
  if (window.matchMedia('(min-width: 768px)').matches) focusAfterWait()
}

async function compact() {
  if (sending.value) return
  resumedNotice.value = null
  const at = shownKey.value
  sending.value = true
  sendError.value = ''
  try {
    await sendCommand(id.value, { name: 'compact' }, machine.value)
  } catch (e) {
    if (e instanceof ApiError && at === shownKey.value) sendError.value = e.message
  } finally {
    sending.value = false
  }
  await nextTick()
  if (at === shownKey.value) focusAfterWait()
}

const stopping = ref(false)
const stopError = ref('')
let stopTimer: ReturnType<typeof setTimeout> | undefined

function stopDone() {
  clearTimeout(stopTimer)
  stopping.value = false
  stopError.value = ''
}

async function stop() {
  if (stopping.value) return
  const at = shownKey.value
  stopError.value = ''
  stopping.value = true
  clearTimeout(stopTimer)
  stopTimer = setTimeout(() => (stopping.value = false), STOP_WAIT_MS)
  try {
    await interruptSession(id.value, machine.value)
  } catch (e) {
    if (!(e instanceof ApiError) || at !== shownKey.value) return
    clearTimeout(stopTimer)
    stopping.value = false
    stopError.value = texts.couldntStop(e.message)
  }
}

const switchError = ref('')

async function pickModel(model: string) {
  const shown = view.value
  if (!shown || model === shown.model) return
  switchError.value = ''
  try {
    const now = await setModel(id.value, model, machine.value)
    if (view.value === shown) shown.model = now
  } catch (e) {
    if (e instanceof ApiError && view.value === shown) {
      switchError.value = texts.settingRejected(e.message)
    }
  }
}

async function pickEffort(effort: string) {
  const shown = view.value
  if (!shown || effort === shown.effort) return
  switchError.value = ''
  try {
    const now = await setEffort(id.value, effort, machine.value)
    if (view.value === shown) shown.effort = now
  } catch (e) {
    if (e instanceof ApiError && view.value === shown) {
      switchError.value = texts.settingRejected(e.message)
    }
  }
}

async function pickMode(mode: string) {
  const shown = view.value
  if (!shown || mode === shown.mode) return
  switchError.value = ''
  try {
    const now = await setMode(id.value, mode, machine.value)
    if (view.value === shown) shown.mode = now
  } catch (e) {
    if (e instanceof ApiError && view.value === shown) {
      switchError.value = texts.settingRejected(e.message)
    }
  }
}

const ending = ref(false)
const endError = ref('')

async function end() {
  const sessionId = id.value
  const m = machine.value
  const at = shownKey.value
  ending.value = true
  endError.value = ''
  try {
    await endSession(sessionId, m)
  } catch (e) {
    if (!(e instanceof ApiError) || at !== shownKey.value) return
    if (e.status === 404) removeSessions([sessionId], m)
    else endError.value = e.message
  } finally {
    ending.value = false
  }
}

const takeOverPressed = reactive(new Set<string>())
const takeOverError = ref('')

async function pressTakeOver() {
  const sessionId = id.value
  const m = machine.value
  const at = shownKey.value
  if (takeOverPressed.has(at)) return
  takeOverError.value = ''
  takeOverPressed.add(at)
  try {
    const failure = await takeOverConversation({ machine: m, id: sessionId })
    if (failure !== null) {
      if (at === shownKey.value) takeOverError.value = texts.couldntTakeOver(failure.message)
      return
    }
  } catch (e) {
    if (!(e instanceof ApiError)) return
    if (e.status === 404) removeSessions([sessionId], m)
    else if (at === shownKey.value) takeOverError.value = whyNotTaken(e, texts.couldntTakeOver)
    return
  } finally {
    takeOverPressed.delete(at)
  }
  await nextTick()
  if (at === shownKey.value) focusOnWide()
}

watch(elsewhere, (now) => {
  takeOverError.value = ''
  if (now) {
    composer.value?.blur()
    return
  }
  sendError.value = ''
  switchError.value = ''
  sendNowError.value = null
  stopDone()
})

const followed = shallowReactive(new Map<string, Promise<boolean>>())
const resumeOf = computed(() => resumeState(machine.value, id.value))
const resuming = computed(() => resumeOf.value.resuming || followed.has(shownKey.value))
const resumable = computed(
  () =>
    current.value !== null &&
    current.value.resumable.ok &&
    view.value !== null &&
    !view.value.unavailable,
)
const notResumable = computed(() => {
  const s = current.value
  if (!s || s.resumable.ok) return null
  if (s.agentStatus !== 'ok') {
    return [texts.status[s.agentStatus], s.agentHint].filter((t) => t).join('. ')
  }
  return s.resumable.reason
})

const resumeError = computed(() => (view.value?.unavailable ? '' : resumeOf.value.error))
const hasBelow = computed(
  () =>
    view.value !== null ||
    readOnly.value ||
    returning.value ||
    resuming.value ||
    resumeError.value !== '',
)

function resume() {
  if (resuming.value || !resumable.value) return
  void startResume(machine.value, id.value)
}

const ended = useTemplateRef('ended')
const takeOverBar = useTemplateRef('takeOverBar')
watch(
  () =>
    ui.dialog === 'none' &&
    ui.inputFocus === shownKey.value &&
    view.value !== null &&
    !returning.value &&
    (talks.value || elsewhere.value || (!live.value && resumable.value && !resuming.value)),
  (isReady) => {
    if (!isReady) return
    ui.inputFocus = null
    if (isFocusHere()) (composer.value ?? takeOverBar.value ?? ended.value)?.focus()
  },
  { immediate: true, flush: 'post' },
)

async function followResume() {
  const sessionId = id.value
  const m = machine.value
  const at = shownKey.value
  const going = startResume(m, sessionId)
  if (followed.get(at) === going) return
  followed.set(at, going)
  try {
    if (!(await going)) return
    const ok = await refreshConversation(sessionId, m)
    if (at !== shownKey.value || followed.get(at) !== going) return
    if (ok && view.value !== null && live.value) {
      resumedNotice.value = { id: at, after: view.value.items.length }
    }
    await nextTick()
    if (at === shownKey.value) focusOnWide()
  } finally {
    if (followed.get(at) === going) followed.delete(at)
  }
}

watch(
  () => (current.value !== null && resumeOf.value.resuming ? shownKey.value : null),
  (key) => {
    if (key !== null) void followResume()
  },
  { immediate: true },
)

watch(
  () => {
    const line = resumedNotice.value
    return (
      line !== null &&
      view.value !== null &&
      view.value.items.slice(line.after).some((i) => i.type === 'user')
    )
  },
  (followed) => {
    if (followed) resumedNotice.value = null
  },
)
watch(live, (now) => {
  if (!now) resumedNotice.value = null
})
watch(
  () => eventsState.reconnecting,
  (now) => {
    if (now) resumedNotice.value = null
  },
)
const noticeLines = computed(() => {
  if (!live.value) return []
  const lines = returnLines(current.value?.returnNotes ?? [])
  if (lines.length > 0) return lines
  return resumedNotice.value?.id === shownKey.value ? [texts.resumedNotice] : []
})

const root = useTemplateRef<HTMLElement>('root')

const scroller = useTemplateRef<HTMLDivElement>('scroller')
const scrolledUp = ref(false)

provide(pictureScrollKey, { scroller, scrolledUp, toBottom: () => toBottom() })

const progressive = useProgressiveBlocks({ blocks, scroller, keyOf: (b) => String(b.key) })
const visible = progressive.visible

let placeTop = 0

// The width is with the scrollbar: one that comes as a group is opened is no other width.
let observed: { width: number; height: number } | null = null
let place: { turn: NonNullable<ConversationUi['anchor']>; block: TopBlock | null } | null = null
let placeFrame: number | null = null
let keptTop: number | null = null

/** The browser may scroll by itself as the width changes, before `onResize` hears of that. */
const widthChanged = (el: HTMLElement) => observed !== null && el.offsetWidth !== observed.width

function readPlace() {
  if (!scroller.value) return
  scrolledUp.value = isScrolledUp(scroller.value)
  placeTop = scroller.value.scrollTop
}

function onScroll() {
  if (!scroller.value || widthChanged(scroller.value)) return
  readPlace()
  if (placeTop !== keptTop) notePlace()
}

function placeNow(): typeof place {
  const turn = anchorNow()
  const el = turn && turnOf(turn.block)
  return turn && { turn, block: el ? topBlock(scroller.value!, el) : null }
}

const turnOf = (key: string) =>
  scroller.value?.querySelector(`[data-turn-key="${key}"]`) ?? null

function notePlace() {
  placeFrame ??= requestAnimationFrame(() => {
    placeFrame = null
    if (!scroller.value || !placedDone || widthChanged(scroller.value)) return
    keptTop = null
    place = placeNow()
  })
}

const keepsPlace = () =>
  keptTop !== null &&
  scroller.value?.scrollTop === keptTop &&
  scroller.value.contains(place?.block?.el ?? null)

function toBottom(smooth = false) {
  const el = scroller.value
  if (!el) return
  const still = window.matchMedia('(prefers-reduced-motion: reduce)').matches
  el.scrollTo({ top: el.scrollHeight, behavior: smooth && !still ? 'smooth' : 'auto' })
  scrolledUp.value = false
  placeTop = el.scrollTop
}

function changedInPlace(
  [nowId, now]: readonly [string, ItemsView | null],
  [beforeId, before]: readonly [string, ItemsView | null],
): boolean {
  return now !== null && before !== null && nowId === beforeId && toRaw(now) === toRaw(before)
}

function noticeScroll() {
  if (scroller.value?.scrollTop !== placeTop) onScroll()
}

function followOrKeepPlace() {
  if (!scrolledUp.value) toBottom()
  else if (!keepsPlace()) notePlace()
}

// Setting scrollTop moves the page at once, but its scroll event comes only with the next frame.
watch(
  () => [id.value, view.value] as const,
  (now, before) => {
    if (changedInPlace(now, before)) noticeScroll()
  },
  { deep: true, flush: 'pre' },
)
watch(
  () => [id.value, view.value] as const,
  (now, before) => {
    if (changedInPlace(now, before)) followOrKeepPlace()
  },
  { deep: true, flush: 'post' },
)
const shownRequests = computed(() =>
  JSON.stringify([
    current.value?.asks,
    workers.value.map((worker) => worker.session.asks.map((ask) => handedOf(worker, ask, ask.note))),
  ]),
)
watch(shownRequests, () => placedDone && noticeScroll(), { flush: 'pre' })
watch(shownRequests, () => placedDone && followOrKeepPlace(), { flush: 'post' })
watch(
  [() => noticeLines.value.join('\n'), sendNowError],
  ([lines, failed]) => {
    const now = lines !== '' || failed !== null
    if (now && placedDone && !scrolledUp.value) toBottom()
  },
  { flush: 'post' },
)

watch(
  () =>
    view.value === null
      ? null
      : {
          id: id.value,
          view: toRaw(view.value),
          running: turnRunning.value,
          last: blocks.value.at(-1)?.key ?? null,
        },
  (now, before) => {
    if (before === null || now === null || now.id !== before.id) return
    if (before.running !== true || now.running !== false || !scrolledUp.value) return
    if (now.view !== before.view) {
      if (before.last !== null) thinkingLater.add(before.last)
      return
    }
    const last = blocks.value[blocks.value.length - 1]
    if (last) thinkingLater.add(last.key)
  },
)
watch(scrolledUp, (up) => {
  if (!up) thinkingLater.clear()
})

// A ResizeObserver also reports once as it starts observing: that only notes the size.
let resizer: ResizeObserver | undefined

function onResize(el: HTMLElement) {
  const now = { width: el.offsetWidth, height: el.clientHeight }
  const before = observed
  observed = now
  if (before === null || !placedDone) return
  if (now.width === before.width && now.height === before.height) return
  if (!scrolledUp.value) toBottom()
  else if (now.width !== before.width) toPlace(el)
}

function toPlace(el: HTMLElement) {
  if (!place) return
  const { turn, block } = place
  let by = block && backToBlock(el, block)
  if (by === null) {
    const whole = turnOf(turn.block)
    if (!whole) return
    by = whole.getBoundingClientRect().top - el.getBoundingClientRect().top - turn.offset
  }
  el.scrollTop += by
  readPlace()
  keptTop = placeTop
}

watch(
  scroller,
  (el) => {
    resizer?.disconnect()
    observed = null
    if (!el) return
    resizer = new ResizeObserver(() => onResize(el))
    resizer.observe(el)
  },
  { immediate: true },
)

onBeforeUnmount(() => {
  flushDraft()
  window.removeEventListener('pagehide', flushDraft)
  stopDraftsNeeded()
  resizer?.disconnect()
  if (placeFrame !== null) cancelAnimationFrame(placeFrame)
  clearTimeout(stopTimer)
  stopEvents()
  stopResync()
  stopMachineResync()
  const shown = entry.value
  if (shown) {
    keepUi()
    releaseConversation(shown.id, shown.machine)
  }
})

let placed = false
let placedDone = false

function anchorNow(): ConversationUi['anchor'] {
  const el = scroller.value
  if (!el || !isScrolledUp(el)) return null
  const top = el.getBoundingClientRect().top
  const all = [...el.querySelectorAll<HTMLElement>('[data-turn-key]')]
  const block = all.find((b) => b.getBoundingClientRect().bottom > top) ?? all.at(-1)
  if (!block) return null
  return { block: block.dataset.turnKey!, offset: block.getBoundingClientRect().top - top }
}

function keepUi() {
  const old = entry.value
  if (!old || !placedDone) return
  old.ui = {
    anchor: anchorNow(),
    openGroups: [...openGroups],
    thinkingLater: [...thinkingLater],
    runningTurnAtLeave: old.view?.turnRunning ? (blocks.value.at(-1)?.key ?? null) : null,
  }
}

function refill(set: Set<number>, keys: number[]) {
  set.clear()
  for (const key of keys) set.add(key)
}

async function show(target: CachedConversation) {
  placed = true
  placedDone = false
  const ui = target.ui
  if (ui !== null) {
    refill(openGroups, ui.openGroups)
    refill(thinkingLater, ui.thinkingLater)
    const ran = ui.runningTurnAtLeave
    if (
      ui.anchor !== null &&
      ran !== null &&
      !blocks.value.some((b) => b.key === ran && b.running)
    ) {
      thinkingLater.add(ran)
    }
  }
  const anchor = ui?.anchor ?? null
  const at = anchor !== null && blocks.value.some((b) => String(b.key) === anchor.block) ? anchor : null
  const drawn = progressive.reset(at)
  await nextTick()
  await drawn
  if (entry.value !== target) return
  if (at === null) {
    toBottom()
  } else {
    readPlace()
  }
  place = placeNow()
  keptTop = null
  markShown(target.id, target.machine)
  placedDone = true
}

watch(
  () => (current.value ? shownKey.value : null),
  (key, old) => {
    if (typedFor !== null) flushDraft()
    const before = entry.value
    if (old !== null && old !== undefined && before) {
      keepUi()
      releaseConversation(before.id, before.machine)
    }
    if (key === null) {
      typedFor = null
      entry.value = null
      return
    }
    const sessionId = id.value
    const m = machine.value
    resetPage()
    typedFor = key
    const draft = loadDraft(key)
    keptText = draft ?? ''
    if (draft !== null) text.value = draft
    focusDraft =
      draft !== null && inCurrentPart.value && window.matchMedia('(min-width: 768px)').matches
    if (focusDraft) void nextTick(focusDraftWhenShown)
    openGroups.clear()
    thinkingLater.clear()
    openEntry(sessionId, m)
  },
  { immediate: true },
)

function openEntry(sessionId: string, m: MachineId) {
  if (readOnly.value && peekConversation(sessionId, m)?.status !== 'ready') {
    entry.value = null
    return
  }
  const target = openConversation(sessionId, m)
  entry.value = target
  placed = false
  placedDone = false
  if (target.status === 'ready') void show(target)
}

watch(readOnly, (now) => {
  if (now) {
    composer.value?.blur()
  } else if (entry.value === null && current.value) {
    openEntry(id.value, machine.value)
  }
})
function isFocusInUse(): boolean {
  const at = document.activeElement
  return at !== null && at !== document.body && !at.matches('a, button')
}

watch(
  () => [shownKey.value, returning.value] as const,
  ([key, now], [oldKey, before]) => {
    const isBack = key === oldKey && before && !now
    if (!isBack || !isFocusInUse()) return
    focusDraft = false
    if (ui.inputFocus === key) ui.inputFocus = null
  },
)

function focusDraftWhenShown() {
  if (!focusDraft || view.value === null || !talks.value) return
  if (!composer.value) return
  focusDraft = false
  if (inCurrentPart.value) composer.value.focus()
}
watch(() => view.value !== null && talks.value, focusDraftWhenShown, {
  immediate: true,
  flush: 'post',
})
watch(
  () => entry.value?.status,
  (status) => {
    if (status === 'ready' && !placed && entry.value) void show(entry.value)
  },
)

watch(
  () =>
    view.value !== null && talks.value && restartState(machine.value, id.value).noteBelow !== '',
  (isThere) => {
    if (isThere) sendError.value = takeNoteBelow(machine.value, id.value)
  },
  { immediate: true, flush: 'post' },
)

const notice = 'self-center text-center text-[13px] text-faint'
</script>

<template>
  <section
    v-if="current"
    ref="root"
    class="relative flex min-h-0 min-w-0 flex-1 flex-col"
    data-test="conversation"
    @dragover="onDragOver"
    @dragleave="onDragLeave"
    @drop="onDrop"
  >
    <!-- Over the whole conversation: a frame in it would keep the drag to itself. -->
    <div
      v-if="dropping"
      class="absolute inset-2 z-20 grid place-items-center rounded-xl border-2 border-dashed border-accent bg-accent-tint text-[15px] font-medium text-fg"
      data-test="drop-pictures"
    >
      {{ dropping === 'rows' ? texts.dropFiles : texts.dropPictures }}
    </div>
    <div class="relative flex min-h-0 flex-1">
      <div
        ref="scroller"
        class="scroll-thin min-w-0 flex-1 overflow-y-auto"
        data-test="scroller"
        @scroll="onScroll"
      >
        <div
          class="mx-auto flex max-w-[780px] flex-col gap-3 px-6 pt-6 pb-4 transition-opacity duration-200 part-narrow:px-3.5 part-narrow:pt-4 motion-reduce:transition-none"
          :class="resuming ? 'opacity-50' : ''"
          :aria-busy="resuming"
          :data-resuming="resuming"
          data-test="conversation-body"
          @focusin="focusedCard = cardOf($event.target)"
          @focusout="onCardFocusOut"
        >
          <p v-if="view === null && readOnly" :class="notice" data-test="machine-unreadable">
            {{ unreadableText }}
          </p>
          <p v-else-if="view === null" :class="notice" data-test="items-loading">
            {{ texts.readingConversation(current.agentName) }}
          </p>
          <p v-else-if="view.unavailable" :class="notice" data-test="items-unavailable">
            {{ texts.conversationUnavailable }}
          </p>
          <template v-else>
            <p v-if="empty && noticeLines.length === 0" :class="notice" data-test="no-content">{{ texts.noContent }}</p>
            <ol v-else class="flex flex-col gap-3" data-test="items">
              <template v-for="block in visible" :key="block.key">
                <TurnBlock
                  :turn="block"
                  :items="view.items"
                  :live="live"
                  :streaming-index="streamingIndex"
                  :open-groups="openGroups"
                  :show-thinking="block.running || thinkingLater.has(block.key)"
                  @toggle-group="toggleGroup"
                >
                  <template #end="{ turn }">
                    <ChangedFiles
                      v-if="turn.changedFiles.length"
                      :files="turn.changedFiles"
                      :items="view.items"
                    />
                  </template>
                </TurnBlock>
              </template>
              <QueuedItem
                v-for="q in view.queued"
                :key="q.queueId"
                :text="q.text"
                :pictures="q.pictures"
                :mail="q.mail"
                :notes="q.notes"
                :spec="specOf(q)"
                :agent-name="current.agentName"
                :deferred="q.deferred"
                :can-send-now="sendNowIds.includes(q.queueId)"
                :sending-now="sendingNow"
                :send-now-error="
                  sendNowError?.queueId === q.queueId ? sendNowError.message : undefined
                "
                :view-only="viewOnly || returning"
                @cancel="cancel(q)"
                @send-now="pressSendNow(q.queueId)"
                @focus-send-now="onSendNowFocus(q.queueId, $event)"
              />
              <li
                v-for="(line, i) in noticeLines"
                :key="`notice-${i}`"
                class="max-w-full self-center text-center text-[12.5px] break-words whitespace-pre-wrap text-faint"
                data-test="resumed-notice"
              >{{ line }}</li>
            </ol>
            <div
              v-if="turnRunning"
              class="flex min-h-[26px] items-center gap-2 text-[14px] text-faint"
              aria-live="polite"
              data-test="working"
            >
              <span class="mark mark-working" aria-hidden="true" />
              <span>{{ compacting ? texts.compacting : texts.agentWorking }}</span>
            </div>
            <template v-if="live && !readOnly">
              <RequestCard
                v-for="r in view.pending"
                :key="`${shownKey}/${r.requestId}`"
                :session-id="current.id"
                :request="r"
                :view-only="viewOnly"
                :waits-for-lead="waitsForLead(r.requestId)"
              />
            </template>
            <HandedCard v-for="h in handed" :key="h.key" :handed="h" data-test="handed-open" />
          </template>
        </div>
      </div>

      <FindBar
        :session-id="id"
        :items="view?.items ?? null"
        :unavailable="view?.unavailable ?? false"
        :root="root"
      />

      <button
        v-if="scrolledUp"
        type="button"
        class="absolute bottom-3 left-1/2 z-[5] inline-grid size-8 -translate-x-1/2 place-items-center rounded-full border border-line-strong bg-surface text-fg shadow-md transition-colors duration-150 hover:bg-surface-hover motion-reduce:transition-none"
        :aria-label="texts.jumpToLatest"
        :data-tip="texts.jumpToLatest"
        data-test="jump-latest"
        @click="toBottom(true)"
      >
        <Icon name="arrowDown" :size="15" />
      </button>
    </div>

    <div
      v-if="hasBelow"
      class="shrink-0 px-6 pt-1 pb-4 part-narrow:px-3 part-narrow:pb-3 [&>*]:mx-auto [&>*]:max-w-[780px]"
    >
      <p
        v-if="readOnly"
        class="flex min-h-[88px] items-center rounded-xl border border-line bg-surface px-4 py-3 text-[13.5px] text-muted"
        role="status"
        data-test="machine-readonly"
      >
        {{ readOnlyText }}
      </p>
      <template v-else>
        <ExtraUsageNotice
          :agents="[{ machine, agentId: current.agentId }]"
          class="mb-2 rounded-xl border border-line bg-surface px-4 py-2.5 text-[13px] text-fg-2"
        />
        <BackgroundDock
          v-if="view !== null && live"
          :key="shownKey"
          :session-id="id"
          :items="current.background ?? []"
          :view-only="viewOnly"
        />
        <TaskDock v-if="view !== null && live" :key="shownKey" />
        <ReturningBar
          v-if="returning"
          :session="current"
          :ending="ending"
          :end-error="endError"
          @end="end"
        />
        <Composer
          v-else-if="view !== null && talks"
          ref="composer"
          v-model="text"
          :session="current"
          :turn-running="turnRunning"
          :can-send="canSend"
          :stopping="stopping"
          :models="view.models"
          :model="view.model"
          :efforts="view.efforts"
          :effort="view.effort"
          :modes="view.modes"
          :mode="view.mode"
          :send-error="sendError"
          :stop-error="stopError"
          :switch-error="switchError"
          :usage="view.usage ?? null"
          :compact-busy="compactionBusy(view)"
          :sending="sending"
          :commands="commands"
          :earlier="earlier.list.value"
          :takes-pictures="picturesTaken"
          :pictures="pictures"
          :too-many-pictures="leftOut"
          :files="files"
          :not-added="notAdded"
          @send="send"
          @pick-earlier="pickEarlier($event.id)"
          @close-earlier="earlier.close()"
          @load-commands="load().catch(() => {})"
          @compact="compact"
          @add-pictures="addFromComputer"
          @remove-picture="removePictures(shownKey, [$event])"
          @remove-file="removeFiles(shownKey, [$event])"
          @retry-picture="retryPicture(machine, $event)"
          @stop="stop"
          @pick-model="pickModel"
          @pick-effort="pickEffort"
          @pick-mode="pickMode"
        >
          <template #more>
            <MoreMenu :session="current" can-end :ending="ending" :end-error="endError" @end="end" />
          </template>
        </Composer>
        <TakeOverBar
          v-else-if="view !== null && elsewhere"
          ref="takeOverBar"
          :session="current"
          :ending="ending"
          :end-error="endError"
          :taking-over="takeOverPressed.has(shownKey)"
          :take-over-error="takeOverError"
          @take-over="pressTakeOver"
          @end="end"
        />
        <EndedBar
          v-else-if="view === null || !live || startingHere"
          ref="ended"
          :session="current"
          :resumable="resumable"
          :not-resumable="view === null || view.unavailable ? null : notResumable"
          :resuming="resuming"
          :resume-error="resumeError"
          @resume="resume"
        />
      </template>
    </div>
  </section>
  <p v-else class="p-6 text-[13.5px] text-muted" data-test="session-loading">{{ texts.loading }}</p>
</template>
