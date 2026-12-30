<script setup lang="ts">
// One conversation, as in V1: nothing on top (the narrow-screen bar with the title is the
// workspace's, NarrowBar.vue, outside this view), the conversation, and below it the
// composer while it runs (the background card and the Tasks card above it) or the ended bar while
// it doesn't; one that runs but is another Hub's (PRD-57) is only read, with the bar to take it
// over in the composer's place. The
// conversation comes from this tab's conversation cache (`conversations.ts`), which reads it and
// applies its events; one the cache holds already shows without waiting (PRD-14). Reading it
// again (a reconnect, Resume) happens in the background, with the conversation left on screen.
// Whether it runs and can be resumed is read from the list, which
// the events keep current; whether a turn runs is read from the conversation. Requests the agent
// waits on are cards at the end. A reader scrolled up stays where they are when content arrives,
// with Jump to latest to go down. The items are drawn as turns (`layoutTurns`): a turn shows
// everything in the order it came, also once it ended (PRD-18), and consecutive tool calls fold
// into a group; the reader opens groups, and what they opened stays open, also across switching
// to another session and back (kept in the cache, PRD-14), until the page is loaded again. Where
// the reader was scrolled to comes back with it. The thinking of a turn that ended goes once the
// reader is at the bottom (PRD-18 decision 3). After Resume, only this screen
// shows a line at the end of the conversation saying it was resumed; it goes once a message is
// sent, the conversation ends, another session is shown or the connection drops, and lives only in
// memory (PRD-13). A conversation can be resumed before it is shown, and is not read meanwhile: the
// ended bar then says so below the empty screen, and stays until the content is there (PRD-48).
// A long conversation is drawn from its last part (or from where the reader was), with more drawn
// above as the reader scrolls near the top (PRD-14). While a compaction runs the
// Working line says "Compacting conversation…" (PRD-21). Text sent that starts with `/` and names one of
// the Hub's commands (by the core's list, `commands.ts`) goes to the core as that command, unless the
// web app runs it itself (`/resume`, which offers the earlier conversations, PRD-48, `/plugins`,
// which opens the plugins of the project, PRD-54, and `/reload`, which restarts the agent so that it
// reads its settings again, PRD-74), anything else as a message; a queued command
// shows as the list says, with a button that cancels it.
// A message sent while the agent works shows as queued until the agent reads it, then stays in the
// turn running (PRD-49); Send now on any of them makes the agent read them all at once, where the
// agent can. Why the agent refused one afterwards shows under the field, only in the
// window that sent it.
// What is typed is kept per conversation (`draft.ts`, PRD-37): as it is typed, on leaving the
// conversation and as the page goes away; it comes back when the conversation opens again, taking
// the focus on a wide screen only.
// The pictures of the message being written (PRD-51) are kept per conversation too, in memory only
// (`pendingPictures.ts`). They are sent with the text, or alone; not with a command, and not while
// one is still uploaded or could not be: a message never goes without a picture it shows. Files can
// be dropped anywhere on the conversation, and rows of a file list too (PRD-70): a picture is added as
// one, any other file of the conversation's machine by its path (`pendingFiles.ts`), which goes at the
// end of the text (`messageFiles.ts`) and is otherwise kept and sent as the pictures are.
// A conversation of another machine (PRD-33, `/m/<machine>/sessions/<id>`) is read from and
// acted on through that machine. While the core cannot reach the machine, or its Hub's API
// differs from this one's, the conversation is read-only: what the cache holds stays, a line
// saying why takes the composer's place, and one with no content yet is not read (it would only
// fail) until the machine is back; its first content then shows from the bottom, as any first
// read does.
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
  takeOver,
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
import { machineOf, machinesState } from '../../machines'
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
import { isRunning } from '../../update'
import { session } from '../../session'
import { isOwn, removeSessions, replaceStarted, sessionsOf } from '../../sessions'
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
import MoreMenu from './MoreMenu.vue'
import QueuedItem from './QueuedItem.vue'
import RequestCard from './RequestCard.vue'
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
// The machine the conversation is on (PRD-33): every call about it goes there.
const machine = computed(() => props.machine)
provide(machineKey, machine)
provide(
  partKey,
  computed(() => props.part),
)
const inCurrentPart = useInCurrentPart()
// Which conversation is shown: an id alone could be another machine's too.
const shownKey = computed(() => `${machine.value}/${id.value}`)
const current = computed(
  () => sessionsOf(machine.value).sessions?.find((s) => s.id === id.value) ?? null,
)
provide(
  conversationPathsKey,
  computed(() => ({ machine: machine.value, cwd: current.value?.cwd ?? null })),
)
const live = computed(() => current.value !== null && current.value.state !== 'ended')
const own = computed(() => (current.value ? isOwn(current.value, machine.value) : null))
const talks = computed(() => live.value && own.value === true)
const viewOnly = computed(() => live.value && !talks.value)
// Being resumed from here: it may run before the core said that it is this Hub's.
const startingHere = computed(() => resumeState(machine.value, id.value).resuming)
const elsewhere = computed(() => live.value && own.value === false && !startingHere.value)
// Its machine cannot be reached now, or runs a Hub whose API differs: read-only.
const machineOffline = computed(
  () => machine.value !== 'local' && sessionsOf(machine.value).offline,
)
const machineIncompatible = computed(
  () =>
    machine.value !== 'local' &&
    (sessionsOf(machine.value).incompatible || machineOf(machine.value)?.compatible === false),
)
// Its Hub is updating (PRD-35): it restarts, and the conversations it runs end.
const machineUpdating = computed(
  () => machine.value !== 'local' && isRunning(machinesState.updates[machine.value]?.update),
)
const readOnly = computed(
  () => machineOffline.value || machineIncompatible.value || machineUpdating.value,
)
// Updating first: a machine restarting its Hub is offline meanwhile too.
const readOnlyText = computed(() =>
  machineUpdating.value
    ? texts.machineUpdatingComposer
    : machineOffline.value
      ? texts.machineOfflineComposer
      : texts.machineIncompatibleComposer,
)
const unreadableText = computed(() =>
  machineUpdating.value
    ? texts.machineUpdatingComposer
    : machineOffline.value
      ? texts.machineOfflineConversation
      : texts.machineIncompatibleComposer,
)
// The cache's entry of the conversation shown; `null` while none is.
const entry = shallowRef<CachedConversation | null>(null)
// The conversation; `null` until the cache has content for it.
const view = computed(() => (entry.value?.status === 'ready' ? entry.value.view : null))
// The line shown after Resume, on this screen only and only in memory: which session and how many
// items there were then. When it goes is set below (PRD-13).
const resumedNotice = ref<{ id: string; after: number } | null>(null)

// The cache applies the events and reads again; here a turn that ends only ends Stopping.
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

/** Forgets what was typed and shown for the session before. */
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

/** Nothing in it: no items, nothing queued, no request. */
const empty = computed(
  () =>
    view.value !== null &&
    !view.value.unavailable &&
    view.value.items.length === 0 &&
    view.value.queued.length === 0 &&
    view.value.pending.length === 0,
)
const turnRunning = computed(() => live.value && view.value !== null && view.value.turnRunning)
// A compaction runs (manual or automatic): the Working line says so (PRD-21 decision 8).
const compacting = computed(
  () =>
    view.value !== null &&
    view.value.items.some((i) => i.type === 'compaction' && i.state === 'pending'),
)

// The conversation as turns and groups of tool calls.
const blocks = computed(() =>
  view.value ? layoutTurns({ items: view.value.items, running: turnRunning.value }) : [],
)
// The agent's to-do list and what each to-do call changed, worked out once for every part that
// shows them (the tool cards, the Tasks card).
const todos = computed(() => todoState(view.value?.items ?? []))
provide(todoStateKey, todos)

/** The answer still coming: the last item while a turn runs. */
const streamingIndex = computed(() =>
  turnRunning.value && view.value ? view.value.items.length - 1 : null,
)

// What the reader opened: groups, by their keys (where their first item is). Kept when the same
// session is read again (a reconnect, read-again); when another one is shown, stored in the
// conversation cache and put back on coming back (PRD-14).
const openGroups = reactive(new Set<number>())
// Turns that ended while the reader was scrolled up: their thinking stays until the reader is back
// at the bottom.
const thinkingLater = reactive(new Set<number>())

function toggleGroup(key: number) {
  if (openGroups.has(key)) openGroups.delete(key)
  else openGroups.add(key)
}

// Other parts (search) make an item visible through this: the group it is in opens as if the
// reader had opened it, and stays open. Tool cards and the scroll position are left alone.
const foldControl: FoldControl = {
  async reveal(index) {
    // Not drawn yet: draw from it to the end first.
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

// Writing.
const composer = useTemplateRef('composer')
const text = ref('')
// A draft was put back on a wide screen: the field to write in takes the focus once it is there.
// On a narrow one it does not, so the keyboard does not come up by itself. Nor does it in a part
// that is not the current one, which has the focus.
let focusDraft = false
// Which conversation the text in the field belongs to. The props may already name another one
// when a save comes due, and while the list is emptied (locking) none is shown.
let typedFor: string | null = null
// What that conversation's draft was when last read or kept here. Only a field changed since is
// written: other tabs share the drafts, and one that never touched the field must not overwrite
// (or, empty, remove) a draft typed in another.
let keptText = ''
let saveTimer: ReturnType<typeof setTimeout> | undefined
/** Keeps what is typed now as the draft of the conversation it was typed in. */
function flushDraft() {
  clearTimeout(saveTimer)
  saveTimer = undefined
  // Signed out, the drafts were all just forgotten: the field going away must not write one back.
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
// The Hub's commands, as the core lists them (PRD-21).
const { commands, load } = useCommands(() => machine.value)
// While a turn runs a message is still sent, and the agent reads it after the step it is at: on a
// computer with Enter (there is no Send button then), on a phone or tablet with the Send button
// beside Stop.
const canSend = computed(
  () =>
    !sending.value &&
    (text.value.trim() !== '' || pictures.value.length + files.value.length > 0) &&
    pictures.value.every((p) => p.state === 'ready'),
)

const pictures = computed(() => pendingPictures(shownKey.value))
const files = computed(() => pendingFiles(shownKey.value))

// What was typed in the card of a request goes once the request is closed, also when it was closed
// while another conversation was shown.
watch(
  () => view.value?.pending.map((r) => r.requestId),
  (open) => {
    if (open) keepRequestDrafts(shownKey.value, open)
  },
  { immediate: true },
)

/** The field to write in is there. */
const writable = computed(() => view.value !== null && talks.value && !readOnly.value)
const picturesTaken = computed(() => writable.value && takesPictures(machine.value))
/** Some were left out as they were added last. */
const leftOut = ref(false)

/** Why some of the rows dropped last were not added. */
const notAdded = ref<string[]>([])

function addFromComputer(added: File[]) {
  notAdded.value = []
  leftOut.value = addPictures(shownKey.value, machine.value, added)
}

/** The formats every agent takes. */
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

/** What is dragged over the conversation, which takes it. */
const dropping = ref<'files' | 'rows' | null>(null)

// A tab carries neither, so it goes on to what takes those.
function dragKind(e: DragEvent): 'files' | 'rows' | null {
  if (writable.value && carriesRows(e)) return 'rows'
  return picturesTaken.value && e.dataTransfer?.types.includes('Files') ? 'files' : null
}

function onDragOver(e: DragEvent) {
  const kind = dragKind(e)
  if (!kind) return
  e.preventDefault()
  // Never a move: a row would be taken from its folder.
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

// The messages this window sent that are not read yet, as `<conversation>/<queue id>`: only here
// does it show why the agent refused one later.
const sentHere = new Set<string>()
// The refusals of messages not known as this window's, kept while one is being sent: the event can
// come before the answer that gives the message's queue id.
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
    // Nothing sent is still waiting; and after the core restarts, queue ids start over.
    for (const sent of sentHere) if (sent.startsWith(`${conversation}/`)) sentHere.delete(sent)
  }
}

function showRefusal(conversation: string, reason: string | undefined) {
  if (reason && conversation === shownKey.value) sendError.value = reason
}

/**
 * Carries out a command the web app runs, which is never sent. The list of earlier conversations is
 * open already while `/resume` is typed, and picking one there is what carries that out.
 */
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

/** Restarts the conversation's agent (PRD-74), or says why not and leaves what is typed. */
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
  // Once it has ended, the ended bar says why it could not be resumed.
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
    // Only text starting with `/` can be a command: anything else goes at once, list or not.
    // Without the list (not read yet, or the read failed) it is read first; failing, nothing is
    // sent, so a command is never sent as a message.
    const list = typed.startsWith('/') ? (commands.value ?? (await load())) : null
    const command = parseCommand(typed, list)
    if (command && hasMore) {
      if (at === shownKey.value) sendError.value = texts.removePicturesFirst
      return
    }
    if (parseWebCommand(typed, list)) {
      // Another conversation may be shown by now: this one keeps it as its draft.
      if (command && at === shownKey.value) runHere(command)
      return
    }
    // A message is sent as it was typed.
    if (command) {
      await sendCommand(sessionId, command, m)
    } else {
      // Without those taken off while the list was read; the core refuses the same one twice.
      sent = added.filter((p) => pendingPictures(at).includes(p))
      sentFiles = named.filter((path) => pendingFiles(at).includes(path))
      // As with pictures, white space around nothing is nothing.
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
    // What was typed stays, and so do the pictures and files.
    if (e instanceof ApiError && e.code === 'PICTURE_GONE') picturesGone(sent)
    if (e instanceof ApiError && at === shownKey.value) sendError.value = e.message
  } finally {
    sending.value = false
    refusedEarly.clear()
  }
}

// Going back to an earlier conversation with `/resume` (PRD-48), offered over the field.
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

/** The command list's entry of a queued command; `null` for a prompt or a command it lacks. */
function specOf(q: QueuedPrompt): CommandSpec | null {
  const name = q.command?.name
  if (name === undefined) return null
  return commands.value?.find((c) => c.name === name) ?? null
}

/**
 * Takes a queued command off the queue. The row goes when the core says it was dropped (an
 * event); a failure (it has started already) shows nothing, the events tell what happened.
 */
function cancel(q: QueuedPrompt) {
  cancelQueued(id.value, q.queueId, machine.value).catch(() => {})
  // The row and its button go: the field to write in takes the focus.
  focusAfterWait()
}

// Send now (PRD-49).
/** The conversations it was pressed in here, until the core answered: its event comes later. */
const sendNowPressed = reactive(new Set<string>())
const sendingNow = computed(
  () => view.value?.sendingNow === true || sendNowPressed.has(shownKey.value),
)
const sendNowError = ref<{ queueId: string; message: string } | null>(null)
/** The queued messages with the button. */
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

// Read, dropped or deferred: the failure is over, also for a later message with the same queue id
// (they start over when the core restarts).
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

// The button that has the focus. One disabled loses it to the page in some browsers, so the page's
// focus alone does not tell once the button goes.
let sendNowFocus: { queueId: string; button: HTMLButtonElement } | null = null

function onSendNowFocus(queueId: string, button: HTMLButtonElement | null) {
  if (button) sendNowFocus = { queueId, button }
  else if (sendNowFocus?.queueId === queueId) sendNowFocus = null
}

// The button with the focus goes: the field to write in takes it, unless the user went elsewhere
// meanwhile. Not on a phone or tablet, where the keyboard would come up. Before the page is
// updated, while the button is still there to have the focus.
watch(sendNowIds, (ids) => {
  if (sendNowFocus === null || ids.includes(sendNowFocus.queueId)) return
  const { button } = sendNowFocus
  sendNowFocus = null
  const at = document.activeElement
  if (at !== null && at !== document.body && at !== button) return
  if (!touchPrimary() && inCurrentPart.value) composer.value?.focus()
})

/** The focus is nowhere, or in this conversation: the user did not go elsewhere on the page. */
function isFocusHere(): boolean {
  const at = document.activeElement
  const content = root.value?.closest('[data-part-content]') ?? root.value
  return at === null || at === document.body || (content?.contains(at) ?? false)
}

/**
 * The field to write in takes the focus once an answer came, unless the user went somewhere else
 * on the page meanwhile.
 */
function focusAfterWait() {
  if (isFocusHere()) composer.value?.focus()
}

/** As `focusAfterWait`, on a wide screen only: on a phone the keyboard would cover the conversation. */
function focusOnWide() {
  if (window.matchMedia('(min-width: 768px)').matches) focusAfterWait()
}

/**
 * Compacts the conversation (PRD-21). The button is the compact command's own, so it names it
 * here; any other command only goes through `/`. What is typed is left as it is, also when empty.
 */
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
  // The button cannot be pressed now: the focus goes back to the field to write in.
  await nextTick()
  if (at === shownKey.value) focusAfterWait()
}

// Stopping: "Stopping…" until the turn ends, or for 10 seconds; then Stop can be pressed again.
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

// The model, effort and permission mode chips: the new value shows once the agent switched.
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

// Ending: answered at once; the conversation shows as ended once the core says so (an event).
// It can be pressed while a turn runs.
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

// Taking over a conversation that runs but is another Hub's (PRD-57).
/** The conversations it was pressed in here, until the answer is in place. */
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
    await replaceStarted(sessionId, m, () => takeOver(sessionId, m))
  } catch (e) {
    if (!(e instanceof ApiError)) return
    if (e.status === 404) removeSessions([sessionId], m)
    else if (at === shownKey.value) takeOverError.value = texts.couldntTakeOver(e.message)
    return
  } finally {
    takeOverPressed.delete(at)
  }
  await nextTick()
  if (at === shownKey.value) focusOnWide()
}

// Another Hub's from now on: the field to write in goes, and with it the focus. No longer: what
// was refused while it was is over.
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

// Resuming. The state is the conversation's (`resume.ts`), whoever started it; what this window
// adds is following one it shows until the content is read again: the core has answered by then,
// so the state alone no longer says so. By conversation, as leaving one does not end it.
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
/** Why Resume cannot be pressed: the agent's status and what to do, or the core's reason. */
const notResumable = computed(() => {
  const s = current.value
  if (!s || s.resumable.ok) return null
  if (s.agentStatus !== 'ok') {
    return [texts.status[s.agentStatus], s.agentHint].filter((t) => t).join('. ')
  }
  return s.resumable.reason
})

/** Why it could not be resumed; not when its history is gone, as it can't be tried again then. */
const resumeError = computed(() => (view.value?.unavailable ? '' : resumeOf.value.error))
/**
 * Whether there is something below the conversation. Before its content is there, only the ended
 * bar, and only to say that it is being resumed or could not be.
 */
const hasBelow = computed(
  () => view.value !== null || readOnly.value || resuming.value || resumeError.value !== '',
)

function resume() {
  if (resuming.value || !resumable.value) return
  void startResume(machine.value, id.value)
}

// A dialog of this conversation is closed, or it takes the place of one that had a dialog open
// (`ui.inputFocus`): the focus comes here once there is something to take it. After the page is
// updated: a dialog going away gives the focus back to where it was, which may be the Send button.
const ended = useTemplateRef('ended')
const takeOverBar = useTemplateRef('takeOverBar')
watch(
  () =>
    ui.dialog === 'none' &&
    ui.inputFocus === shownKey.value &&
    view.value !== null &&
    (talks.value || elsewhere.value || (!live.value && resumable.value && !resuming.value)),
  (isReady) => {
    if (!isReady) return
    ui.inputFocus = null
    if (isFocusHere()) (composer.value ?? takeOverBar.value ?? ended.value)?.focus()
  },
  { immediate: true, flush: 'post' },
)

/**
 * Follows the resume going on of the conversation shown: once it runs and is read again, the line
 * saying so and the focus, if it is (still, or again) the one shown then.
 */
async function followResume() {
  const sessionId = id.value
  const m = machine.value
  const at = shownKey.value
  // One is going on, so this gives its promise and starts nothing.
  const going = startResume(m, sessionId)
  if (followed.get(at) === going) return
  followed.set(at, going)
  try {
    if (!(await going)) return
    // Read again in the background: what is on screen stays until the new content arrives.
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

// One that ended before its conversation was shown is not followed: nothing says it was resumed.
watch(
  () => (current.value !== null && resumeOf.value.resuming ? shownKey.value : null),
  (key) => {
    if (key !== null) void followResume()
  },
  { immediate: true },
)

// The resumed line goes once a user message follows it (from this window or another, sent or
// not), once the conversation ends, and once the connection drops.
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
const showResumed = computed(() => live.value && resumedNotice.value?.id === shownKey.value)

// The conversation's own element: Ctrl+F in a field outside it and the parts stays the browser's.
const root = useTemplateRef<HTMLElement>('root')

// Where the reader is. Content that arrives scrolls along only for a reader at the bottom.
const scroller = useTemplateRef<HTMLDivElement>('scroller')
const scrolledUp = ref(false)

// A picture card keeps the reader's place when its height changes (PRD-24).
provide(pictureScrollKey, { scroller, scrolledUp, toBottom: () => toBottom() })

// The blocks drawn: the last part first, more above as the reader nears the top (PRD-14).
const progressive = useProgressiveBlocks({ blocks, scroller, keyOf: (b) => String(b.key) })
const visible = progressive.visible

// The scroll position `scrolledUp` was last worked out at.
let placeTop = 0

// The size of the scrolled area as last heard of; `null` before the first time. The width is with
// the scrollbar, here and below: one that comes as a group is opened is no other width.
let observed: { width: number; height: number } | null = null
// What is at the top as the last scroll left it, for when the width changes: every line is then
// drawn anew, and by the time that is heard of it may be somewhere else. The turn is for when the
// block in it is gone (its group folded, its answer drawn again).
let place: { turn: NonNullable<ConversationUi['anchor']>; block: TopBlock | null } | null = null
let placeFrame: number | null = null
// Where a change of width scrolled to: its scroll event is not the reader's, and noting the place
// again each time would let it drift.
let keptTop: number | null = null

/**
 * The browser may scroll by itself as the width changes, before `onResize` hears of that: where it
 * ends up then is not where the reader was.
 */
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
  // Many blocks are measured: once a frame is enough.
  placeFrame ??= requestAnimationFrame(() => {
    placeFrame = null
    if (!scroller.value || !placedDone || widthChanged(scroller.value)) return
    keptTop = null
    place = placeNow()
  })
}

/**
 * A change of width scrolled last, not the reader, and what they had at the top is still there: noted
 * again at this width, it would be a line off at the next one.
 */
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

/** The conversation shown, its content changed in place (not another one, not read again). */
function changedInPlace(
  [nowId, now]: readonly [string, ItemsView | null],
  [beforeId, before]: readonly [string, ItemsView | null],
): boolean {
  return now !== null && before !== null && nowId === beforeId && toRaw(now) === toRaw(before)
}

// Where the reader is, read again before the change is drawn when they have moved since. Setting
// scrollTop moves the page at once, but its scroll event comes only with the next frame: an event
// that lands in between would otherwise find `scrolledUp` still false and take a reader who just
// scrolled up back down. Before the page is updated, the scroll position is still the reader's
// own. Only a moved position counts: a scrolled area that changed height (a card above the
// composer came, went or opened, the window resized) is handled by the ResizeObserver below,
// which keeps a reader at the bottom there and leaves a reader scrolled up where they are.
watch(
  () => [id.value, view.value] as const,
  (now, before) => {
    if (changedInPlace(now, before) && scroller.value?.scrollTop !== placeTop) onScroll()
  },
  { deep: true, flush: 'pre' },
)
// New content of the conversation shown (its content changed in place by the events) follows only
// when the reader is at the bottom. Showing another conversation, and its content replaced as a
// whole by a read in the background, scroll nothing here: where a conversation starts is set
// when it is shown (`show`).
watch(
  () => [id.value, view.value] as const,
  (now, before) => {
    if (!changedInPlace(now, before)) return
    if (!scrolledUp.value) toBottom()
    // The answer at the top may just have been drawn again, as other elements.
    else if (!keepsPlace()) notePlace()
  },
  { deep: true, flush: 'post' },
)
// The resumed line comes after the conversation was read again, and why Send now failed after its
// event: a reader at the bottom stays there.
watch(
  [showResumed, sendNowError],
  ([resumed, failed]) => {
    const now = resumed || failed !== null
    if (now && !scrolledUp.value) toBottom()
  },
  { flush: 'post' },
)

// A turn that ends (normally, or as the session ends) while the reader is scrolled up keeps its
// thinking until they are back at the bottom. Only a turn of the conversation shown counts:
// showing another conversation ends nothing. Content replaced as a whole by a read in the
// background while a turn ends counts for the thinking only (scrolling stays as PRD-14 says); by
// then `blocks` is the new content's, so the turn is the last one of the content before
// (`before.last`).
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

// The scrolled area changing height (the cards above the composer coming, going, opening or
// changing rows, the window resized): a reader at the bottom stays there, one scrolled up stays
// where they are (DESIGN-20 D7). Changing width (PRD-42), it draws every line anew: one scrolled
// up keeps what is at the top there. Whether they were at the bottom is `scrolledUp` as
// the last scroll left it: worked out again here, an area 148px shorter would count a reader at
// the bottom as scrolled up. The first report after observing only notes the size, and so does any while
// `show` puts the conversation in place (it puts the reader at their anchor itself).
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

/** Puts what was at the top back where the last scroll left it. */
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

// Whether the conversation shown now has been put in place (started, and done): once per
// showing, as soon as the cache has content for it.
let placed = false
let placedDone = false

/**
 * Where the reader is: the first block whose bottom is below the top of the scrolled area (or the
 * last block, when none is), and how far its top is from that top; `null` at the bottom.
 */
function anchorNow(): ConversationUi['anchor'] {
  const el = scroller.value
  if (!el || !isScrolledUp(el)) return null
  const top = el.getBoundingClientRect().top
  const all = [...el.querySelectorAll<HTMLElement>('[data-turn-key]')]
  const block = all.find((b) => b.getBoundingClientRect().bottom > top) ?? all.at(-1)
  if (!block) return null
  return { block: block.dataset.turnKey!, offset: block.getBoundingClientRect().top - top }
}

/**
 * Stores how the conversation shown looks in its cache entry, before another is shown or the
 * window goes: where the reader is, what is open, and the turn running. Called while the page
 * still shows it; the props (and so `live`) may already be the next one's, so whether a turn
 * runs is read from the entry's own content.
 */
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

/** Fills `set` with `keys` only. */
function refill(set: Set<number>, keys: number[]) {
  set.clear()
  for (const key of keys) set.add(key)
}

/**
 * Puts the conversation shown in place once its content is drawn: as it was left (what was open,
 * where the reader was), or at the bottom the first time.
 */
async function show(target: CachedConversation) {
  placed = true
  placedDone = false
  const ui = target.ui
  if (ui !== null) {
    refill(openGroups, ui.openGroups)
    refill(thinkingLater, ui.thinkingLater)
    // The turn running when the reader left mid-way has ended since: it keeps its thinking until
    // they come down (PRD-18 decision 3).
    const ran = ui.runningTurnAtLeave
    if (
      ui.anchor !== null &&
      ran !== null &&
      !blocks.value.some((b) => b.key === ran && b.running)
    ) {
      thinkingLater.add(ran)
    }
  }
  // Started at once, so the frame that shows it draws only its last part (or from the anchor on).
  // An anchor whose block is gone counts as none: the bottom.
  const anchor = ui?.anchor ?? null
  const at = anchor !== null && blocks.value.some((b) => String(b.key) === anchor.block) ? anchor : null
  const drawn = progressive.reset(at)
  await nextTick()
  await drawn
  // Left again before it was drawn: nothing to put in place, and it was not seen.
  if (entry.value !== target) return
  if (at === null) {
    toBottom()
  } else {
    // Where the reader is now, not where they were in the conversation shown before.
    readPlace()
  }
  place = placeNow()
  keptTop = null
  markShown(target.id, target.machine)
  placedDone = true
}

// Shown once the session is known to be on the list (after a reload the list may still be on
// its way), and again whenever the props name another session.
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
    // Set either way: a focus the conversation before never took is not this one's.
    focusDraft =
      draft !== null && inCurrentPart.value && window.matchMedia('(min-width: 768px)').matches
    if (focusDraft) void nextTick(focusDraftWhenShown)
    openGroups.clear()
    thinkingLater.clear()
    openEntry(sessionId, m)
  },
  { immediate: true },
)

/**
 * Shows the cache's entry of the conversation, reading it when there is none, unless its
 * machine cannot be read now and the cache has no content for it: then nothing is shown (and
 * nothing read) until it can be.
 */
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

// Gone read-only: the field to write in goes, and with it the focus. Back again: a conversation
// that waited for its machine is read now.
watch(readOnly, (now) => {
  if (now) {
    composer.value?.blur()
  } else if (entry.value === null && current.value) {
    openEntry(id.value, machine.value)
  }
})
// A draft put back takes the focus once the field to write in is there.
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
// A conversation the cache had no content for yet is put in place once the content arrives.
watch(
  () => entry.value?.status,
  (status) => {
    if (status === 'ready' && !placed && entry.value) void show(entry.value)
  },
)

// What a restart could not set again (PRD-54). After the page is updated: showing another
// conversation empties what is said under the field.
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
            <p v-if="empty && !showResumed" :class="notice" data-test="no-content">{{ texts.noContent }}</p>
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
                :spec="specOf(q)"
                :agent-name="current.agentName"
                :deferred="q.deferred"
                :can-send-now="sendNowIds.includes(q.queueId)"
                :sending-now="sendingNow"
                :send-now-error="
                  sendNowError?.queueId === q.queueId ? sendNowError.message : undefined
                "
                :view-only="viewOnly"
                @cancel="cancel(q)"
                @send-now="pressSendNow(q.queueId)"
                @focus-send-now="onSendNowFocus(q.queueId, $event)"
              />
              <li
                v-if="showResumed"
                class="self-center text-center text-[12.5px] break-words whitespace-pre-wrap text-faint"
                data-test="resumed-notice"
              >{{ texts.resumedNotice }}</li>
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
              />
            </template>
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
      <!-- In the composer's place, as the ended bar is. -->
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
        <!-- A new one for another session, so it starts closed there. -->
        <BackgroundDock
          v-if="view !== null && live"
          :key="shownKey"
          :session-id="id"
          :items="current.background ?? []"
          :view-only="viewOnly"
        />
        <TaskDock v-if="view !== null && live" :key="shownKey" />
        <!-- None of the three while it is not known yet whose it is. -->
        <Composer
          v-if="view !== null && talks"
          ref="composer"
          v-model="text"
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
