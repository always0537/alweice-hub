<script setup lang="ts">
// One conversation, as in V1: nothing on top (on a narrow screen a bar with the button that opens
// the conversation list, the status mark and the title), the conversation, and below it the
// composer while it runs or Resume while it doesn't. The conversation is the core's
// snapshot with the session's events applied on top (events that arrive before the snapshot wait,
// and only those after it count). Whether it runs and can be resumed is read from the list, which
// the events keep current; whether a turn runs is read from the conversation. Requests the agent
// waits on are cards at the end.
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import {
  ApiError,
  endSession,
  getItems,
  interruptSession,
  resumeSession,
  sendPrompt,
  setMode,
  setModel,
  type ItemsView,
} from '../../api'
import { applyEvent } from '../../conversation'
import { onResync, onSessionEvent, type SessionEvent } from '../../events'
import {
  registerTabSeq,
  removeSessions,
  replaceSession,
  replaceSessionFrom,
  sessionsState,
  statusOf,
  titleOf,
} from '../../sessions'
import { texts } from '../../texts'
import { setDrawer } from '../../ui'
import Icon from '../ui/Icon.vue'
import StatusMark from '../ui/StatusMark.vue'
import Composer from './Composer.vue'
import ConversationItem from './ConversationItem.vue'
import QueuedItem from './QueuedItem.vue'
import RequestCard from './RequestCard.vue'

const route = useRoute()
const id = computed(() => String(route.params.id))
const current = computed(() => sessionsState.sessions?.find((s) => s.id === id.value) ?? null)
const live = computed(() => current.value !== null && current.value.state !== 'ended')

// The conversation; `null` while it is read.
const view = ref<ItemsView | null>(null)
let reading = 0
// The session being read, and its events that arrived before the snapshot.
let readingId: string | null = null
let early: SessionEvent[] = []

async function read(sessionId: string) {
  const mine = ++reading
  view.value = null
  readingId = sessionId
  early = []
  try {
    const answer = await getItems(sessionId)
    if (mine !== reading) return
    const waited = early
    early = []
    let again = false
    for (const e of waited) {
      if (e.seq > answer.seq && applyEvent(answer, e) === 'read-again') again = true
    }
    view.value = answer
    // The history may hold a newer title and time than the list.
    replaceSessionFrom(answer.session, answer.seq)
    registerTabSeq(sessionId, answer.seq)
    if (again) await read(sessionId)
  } catch (e) {
    if (mine !== reading) return
    // Removed in another window: take it off this one too.
    if (e instanceof ApiError && e.status === 404) removeSessions([sessionId])
    // Unreachable is already on screen.
  }
}

function onEvent(e: SessionEvent) {
  if (e.session !== readingId) return
  const shown = view.value
  if (shown === null) {
    early.push(e)
    return
  }
  if (e.seq <= shown.seq) return
  if (e.type === 'session.turn_ended') stopDone()
  if (applyEvent(shown, e) === 'read-again') read(e.session)
}

const stopEvents = onSessionEvent(onEvent)
const stopResync = onResync(() => {
  if (readingId !== null && current.value) read(readingId)
})

/** Forgets what was typed and shown for the session before. */
function resetPage() {
  text.value = ''
  sendError.value = ''
  switchError.value = ''
  endError.value = ''
  resumeError.value = ''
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

// Writing.
const text = ref('')
const sending = ref(false)
const sendError = ref('')
// While a turn runs there is no Send button, yet Enter sends: the core queues it.
const canSend = computed(() => !sending.value && text.value.trim() !== '')

async function send() {
  if (!canSend.value) return
  const sessionId = id.value
  sending.value = true
  sendError.value = ''
  try {
    // Sent as it was typed.
    await sendPrompt(sessionId, text.value)
    if (sessionId === id.value) text.value = ''
  } catch (e) {
    // What was typed stays.
    if (e instanceof ApiError && sessionId === id.value) sendError.value = e.message
  } finally {
    sending.value = false
  }
}

// Stopping: "Stopping…" until the turn ends, or for 10 seconds; then Stop can be pressed again.
const STOP_WAIT_MS = 10_000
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
  const sessionId = id.value
  stopError.value = ''
  stopping.value = true
  clearTimeout(stopTimer)
  stopTimer = setTimeout(() => (stopping.value = false), STOP_WAIT_MS)
  try {
    await interruptSession(sessionId)
  } catch (e) {
    if (!(e instanceof ApiError) || sessionId !== id.value) return
    clearTimeout(stopTimer)
    stopping.value = false
    stopError.value = texts.couldntStop(e.message)
  }
}

// The model and permission mode chips: the new value shows once the agent switched.
const switchError = ref('')

async function pickModel(model: string) {
  const shown = view.value
  if (!shown || model === shown.model) return
  switchError.value = ''
  try {
    const now = await setModel(id.value, model)
    if (view.value === shown) shown.model = now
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
    const now = await setMode(id.value, mode)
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
  ending.value = true
  endError.value = ''
  try {
    await endSession(sessionId)
  } catch (e) {
    if (!(e instanceof ApiError) || sessionId !== id.value) return
    if (e.status === 404) removeSessions([sessionId])
    else endError.value = e.message
  } finally {
    ending.value = false
  }
}

// Resuming.
const resuming = ref(false)
const resumeError = ref('')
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

async function resume() {
  if (resuming.value || !resumable.value) return
  const sessionId = id.value
  resuming.value = true
  resumeError.value = ''
  try {
    const resumed = await resumeSession(sessionId)
    replaceSession(resumed)
    if (sessionId === id.value) read(sessionId)
  } catch (e) {
    if (!(e instanceof ApiError) || sessionId !== id.value) return
    if (e.status === 404) removeSessions([sessionId])
    else resumeError.value = texts.couldntResume(e.message)
  } finally {
    resuming.value = false
  }
}

// Copying the id.
const copyLabel = ref<string>(texts.copy)
let copyTimer: ReturnType<typeof setTimeout> | undefined

async function copyId() {
  const s = current.value
  if (!s) return
  let label: string
  try {
    await navigator.clipboard.writeText(s.agentSessionId)
    label = texts.copied
  } catch {
    label = texts.copyFailed
  }
  copyLabel.value = label
  clearTimeout(copyTimer)
  copyTimer = setTimeout(() => (copyLabel.value = texts.copy), 2000)
}

const smallButton = 'rounded border border-slate-300 px-2 py-1 text-sm hover:bg-slate-100'
const primary = 'rounded bg-slate-900 px-4 py-2 text-white disabled:opacity-60'

onBeforeUnmount(() => {
  clearTimeout(copyTimer)
  clearTimeout(stopTimer)
  stopEvents()
  stopResync()
  reading++
})

// Read once the session is known to be on the list (after a reload the list may still be on its
// way), and again whenever the address moves to another session.
watch(
  () => (current.value ? id.value : null),
  (sessionId) => {
    if (sessionId === null) return
    resetPage()
    read(sessionId)
  },
  { immediate: true },
)

const notice = 'self-center text-center text-[13px] text-faint'
</script>

<template>
  <section v-if="current" class="flex min-h-0 min-w-0 flex-1 flex-col" data-test="conversation">
    <header
      class="flex h-11 shrink-0 items-center gap-1.5 border-b border-line px-1.5 md:hidden"
      data-test="narrow-bar"
    >
      <button
        type="button"
        class="inline-grid size-7 shrink-0 place-items-center rounded-md text-muted transition-colors duration-100 hover:bg-sunken hover:text-fg"
        :aria-label="texts.openConversationList"
        :data-tip="texts.openConversationList"
        data-test="open-list"
        @click="setDrawer(true)"
      >
        <Icon name="menu" />
      </button>
      <StatusMark :status="statusOf(current)" />
      <h1 class="min-w-0 flex-1 truncate text-[13.5px] font-medium text-fg" data-test="narrow-title">
        {{ titleOf(current) }}
      </h1>
    </header>

    <div class="relative flex min-h-0 flex-1">
      <div
        class="scroll-thin min-w-0 flex-1 overflow-y-auto"
        data-test="scroller"
      >
        <div
          class="mx-auto flex max-w-[780px] flex-col gap-3 px-6 pt-6 pb-4 transition-opacity duration-200 max-md:px-3.5 max-md:pt-4 motion-reduce:transition-none"
          :class="resuming ? 'opacity-50' : ''"
          :aria-busy="resuming"
          :data-resuming="resuming"
          data-test="conversation-body"
        >
          <p v-if="view === null" :class="notice" data-test="items-loading">
            {{ texts.readingConversation(current.agentName) }}
          </p>
          <p v-else-if="view.unavailable" :class="notice" data-test="items-unavailable">
            {{ texts.conversationUnavailable }}
          </p>
          <template v-else>
            <p v-if="empty" :class="notice" data-test="no-content">{{ texts.noContent }}</p>
            <ol v-else class="flex flex-col gap-3" data-test="items">
              <ConversationItem
                v-for="(item, i) in view.items"
                :key="i"
                :item="item"
                :live="live"
                :streaming="turnRunning && i === view.items.length - 1"
              />
              <QueuedItem v-for="q in view.queued" :key="q.queueId" :text="q.text" />
            </ol>
            <div
              v-if="turnRunning"
              class="flex min-h-[26px] items-center gap-2 text-[14px] text-faint"
              aria-live="polite"
              data-test="working"
            >
              <span class="mark mark-working" aria-hidden="true" />
              <span>{{ texts.agentWorking }}</span>
            </div>
            <template v-if="live">
              <RequestCard
                v-for="r in view.pending"
                :key="r.requestId"
                :session-id="current.id"
                :request="r"
              />
            </template>
          </template>
        </div>
      </div>

    </div>

    <div
      v-if="view !== null"
      class="shrink-0 px-6 pt-1 pb-4 max-md:px-3 max-md:pb-3 [&>*]:mx-auto [&>*]:max-w-[780px]"
    >
      <Composer
        v-if="live"
        v-model="text"
        :turn-running="turnRunning"
        :can-send="canSend"
        :stopping="stopping"
        :models="view.models"
        :model="view.model"
        :modes="view.modes"
        :mode="view.mode"
        :send-error="sendError"
        :stop-error="stopError"
        :switch-error="switchError"
        @send="send"
        @stop="stop"
        @pick-model="pickModel"
        @pick-mode="pickMode"
      >
        <template #more>
          <button
            type="button"
            class="inline-grid size-7 shrink-0 place-items-center rounded-md text-muted hover:bg-surface-hover hover:text-fg"
            :aria-label="texts.conversationDetails"
            :data-tip="texts.conversationDetails"
            data-test="more"
          >
            <Icon name="more" />
          </button>
        </template>
      </Composer>
      <!-- Temporary: moves into the details menu (Commit 3). -->
      <div class="mt-2 flex flex-col gap-1 text-[13px] text-muted">
        <span data-test="session-agent">{{ current.agentName }}</span>
        <span class="break-all" data-test="session-cwd">{{ current.cwd }}</span>
        <span class="flex flex-wrap items-center gap-2">
          {{ texts.sessionId }}
          <code data-test="session-id">{{ current.agentSessionId }}</code>
          <button type="button" data-test="copy-id" @click="copyId">{{ copyLabel }}</button>
          <button v-if="live" type="button" :disabled="ending" data-test="end-session" @click="end">
            {{ texts.end }}
          </button>
        </span>
        <p v-if="endError" class="text-error" role="alert" data-test="end-error">{{ endError }}</p>
      </div>
      <div
        v-if="!live"
        class="flex flex-col items-start gap-2 border-t border-slate-200 pt-4"
        data-test="ended"
      >
        <p v-if="current.exitReason !== null" class="break-words" data-test="exited">
          {{ texts.exited(current.agentName, current.exitReason) }}
        </p>
        <div class="flex flex-wrap items-center gap-3">
          <button
            type="button"
            :class="primary"
            :disabled="resuming || !resumable"
            data-test="resume"
            @click="resume"
          >
            {{ resuming ? texts.resuming : texts.resume }}
          </button>
          <span v-if="notResumable" class="text-sm text-slate-600" data-test="not-resumable">
            {{ notResumable }}
          </span>
        </div>
        <p v-if="resumeError" class="flex flex-wrap items-center gap-3" data-test="resume-error">
          <span class="text-red-700" role="alert">{{ resumeError }}</span>
          <button type="button" :class="smallButton" data-test="resume-retry" @click="resume">
            {{ texts.retry }}
          </button>
        </p>
      </div>
    </div>
  </section>
  <p v-else class="p-6 text-[13.5px] text-muted" data-test="session-loading">{{ texts.loading }}</p>
</template>
