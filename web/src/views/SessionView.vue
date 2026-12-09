<script setup lang="ts">
// One session: what it is, a way to copy its id for the agent's own CLI, End (while it runs),
// Remove, and its conversation. A running session's conversation is the core's snapshot with the
// session's events applied on top (events that arrive before the snapshot wait, and only those
// after it count); below it are the model and mode menus, the field to write in, and Stop while
// the agent answers. Requests the agent waits on are shown as cards. Below a session that does
// not run there is only Resume (with why the agent exited, or why it cannot be resumed). Whether
// it runs and can be resumed is read from the list, which the events keep current. Everything
// from the agent is shown as text, never as HTML.
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import {
  ApiError,
  deleteSession,
  endSession,
  getItems,
  interruptSession,
  resumeSession,
  sendPrompt,
  setMode,
  setModel,
  type Choice,
  type ItemsView,
} from '../api'
import { applyEvent } from '../conversation'
import { onResync, onSessionEvent, type SessionEvent } from '../events'
import ModalDialog from '../components/ModalDialog.vue'
import RequestCard from '../components/RequestCard.vue'
import SelectMenu from '../components/SelectMenu.vue'
import {
  registerTabSeq,
  removeSessions,
  replaceSession,
  replaceSessionFrom,
  sessionsState,
} from '../sessions'
import { texts } from '../texts'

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
    if (again) read(sessionId)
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
  modelError.value = ''
  modeError.value = ''
  endError.value = ''
  resumeError.value = ''
  stopDone()
}

// Writing.
const text = ref('')
const sending = ref(false)
const sendError = ref('')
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

/** Enter sends; Shift+Enter (and Enter while composing) goes to the next line. */
function onKey(e: KeyboardEvent) {
  if (e.key !== 'Enter' || e.shiftKey || e.isComposing) return
  e.preventDefault()
  void send()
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

// The model and mode menus: the new value shows once the agent switched.
const modelError = ref('')
const modeError = ref('')
const asOptions = (list: Choice[] | null | undefined) =>
  (list ?? []).map((c) => ({ value: c.id, label: c.name }))
const modelOptions = computed(() => asOptions(view.value?.models))
const modeOptions = computed(() => asOptions(view.value?.modes))

async function pickModel(model: string) {
  const shown = view.value
  if (!shown || model === shown.model) return
  modelError.value = ''
  try {
    const now = await setModel(id.value, model)
    if (view.value === shown) shown.model = now
  } catch (e) {
    if (e instanceof ApiError && view.value === shown) {
      modelError.value = texts.couldntSwitch(e.message)
    }
  }
}

async function pickMode(mode: string) {
  const shown = view.value
  if (!shown || mode === shown.mode) return
  modeError.value = ''
  try {
    const now = await setMode(id.value, mode)
    if (view.value === shown) shown.mode = now
  } catch (e) {
    if (e instanceof ApiError && view.value === shown) {
      modeError.value = texts.couldntSwitch(e.message)
    }
  }
}

// Ending: answered at once; the session shows as ended once the core says so (an event).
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

// Removing, after asking.
const removing = ref(false)
const removeError = ref('')

function askRemove() {
  removeError.value = ''
  removing.value = true
}

async function confirmRemove() {
  const sessionId = id.value
  try {
    await deleteSession(sessionId)
  } catch (e) {
    if (!(e instanceof ApiError)) return
    if (e.status !== 404) {
      removeError.value = e.message
      return
    }
    // Already gone: nothing left to remove.
  }
  removing.value = false
  removeSessions([sessionId])
}

const button = 'rounded border border-slate-300 px-3 py-1.5 hover:bg-slate-100 disabled:opacity-60'
const smallButton = 'rounded border border-slate-300 px-2 py-1 text-sm hover:bg-slate-100'
const primary = 'rounded bg-slate-900 px-4 py-2 text-white disabled:opacity-60'
const mark = 'text-xs text-slate-500'
</script>

<template>
  <section v-if="current" class="flex flex-col gap-6">
    <header class="flex flex-col gap-2 border-b border-slate-200 pb-4" data-test="session-header">
      <div class="flex items-start justify-between gap-4">
        <h1 class="text-2xl font-semibold break-words" data-test="session-heading">
          {{ current.title || texts.untitled }}
        </h1>
        <div class="flex shrink-0 gap-2">
          <button
            v-if="live"
            type="button"
            :class="button"
            :disabled="ending"
            data-test="end-session"
            @click="end"
          >
            {{ texts.end }}
          </button>
          <button type="button" :class="button" data-test="remove-session" @click="askRemove">
            {{ texts.remove }}
          </button>
        </div>
      </div>
      <p v-if="endError" class="text-red-700" role="alert" data-test="end-error">
        {{ endError }}
      </p>
      <p class="flex flex-wrap gap-x-4 text-sm text-slate-600">
        <span data-test="session-agent">{{ current.agentName }}</span>
        <span class="break-all" data-test="session-cwd">{{ current.cwd }}</span>
      </p>
      <p class="flex flex-wrap items-center gap-2 text-sm">
        <span class="font-medium">{{ texts.sessionId }}</span>
        <code class="rounded bg-slate-100 px-1.5 py-0.5 break-all" data-test="session-id">
          {{ current.agentSessionId }}
        </code>
        <button type="button" :class="smallButton" data-test="copy-id" @click="copyId">
          {{ copyLabel }}
        </button>
      </p>
    </header>

    <p v-if="view === null" data-test="items-loading">{{ texts.loading }}</p>
    <p v-else-if="view.unavailable" data-test="items-unavailable">
      {{ texts.historyUnavailable }}
    </p>
    <ol v-else class="flex flex-col gap-3" data-test="items">
      <li v-for="(item, i) in view.items" :key="i" :data-item="item.type" data-test="item">
        <div v-if="item.type === 'user'" class="ml-auto flex max-w-[85%] flex-col items-end gap-1">
          <p
            class="rounded-lg bg-slate-900 px-3 py-2 whitespace-pre-wrap text-white"
            data-test="item-text"
          >
            {{ item.text }}
          </p>
          <span v-if="item.sent === false" :class="mark" data-test="not-sent">
            {{ texts.notSent }}
          </span>
        </div>
        <p
          v-else-if="item.type === 'assistant'"
          class="max-w-[85%] rounded-lg bg-slate-100 px-3 py-2 whitespace-pre-wrap"
          data-test="item-text"
        >
          {{ item.text }}
        </p>
        <div
          v-else-if="item.type === 'tool'"
          class="flex items-center justify-between gap-3 rounded border border-slate-200 px-3 py-2 text-sm"
          data-test="tool"
        >
          <span class="break-all" data-test="tool-title">{{ item.title }}</span>
          <span
            v-if="item.ok !== null"
            :class="item.ok ? 'text-emerald-700' : 'text-red-700'"
            data-test="tool-status"
          >
            {{ item.ok ? texts.toolDone : texts.toolFailed }}
          </span>
        </div>
        <div
          v-else-if="item.type === 'request'"
          class="flex items-center justify-between gap-3 rounded border border-slate-200 px-3 py-2 text-sm"
          :data-kind="item.kind"
          data-test="answered-request"
        >
          <span class="break-words whitespace-pre-wrap" data-test="request-title">{{ item.title }}</span>
          <span v-if="item.label !== null" class="font-medium" data-test="request-label">
            {{ item.label }}
          </span>
          <span v-else :class="mark" data-test="request-cancelled">{{ texts.cancelled }}</span>
        </div>
        <p v-else class="text-center text-sm text-slate-500" data-test="notice">{{ item.text }}</p>
      </li>
      <li
        v-for="q in view.queued"
        :key="q.queueId"
        data-item="queued"
        data-test="item"
        class="ml-auto flex max-w-[85%] flex-col items-end gap-1"
      >
        <p
          class="rounded-lg bg-slate-700 px-3 py-2 whitespace-pre-wrap text-white"
          data-test="item-text"
        >
          {{ q.text }}
        </p>
        <span :class="mark" data-test="queued">{{ texts.queued }}</span>
      </li>
    </ol>

    <template v-if="view !== null && live">
      <RequestCard
        v-for="r in view.pending"
        :key="r.requestId"
        :session-id="current.id"
        :request="r"
      />

      <div class="flex flex-col gap-3 border-t border-slate-200 pt-4" data-test="chat">
        <div
          v-if="modelOptions.length > 0 || modeOptions.length > 0"
          class="flex flex-wrap items-end gap-4 text-sm"
        >
          <div v-if="modelOptions.length > 0" class="flex flex-col gap-1" data-test="model-menu">
            <span id="session-model-label" class="font-medium">{{ texts.modelLabel }}</span>
            <SelectMenu
              id="session-model"
              :model-value="view.model ?? ''"
              :options="modelOptions"
              labelledby="session-model-label"
              @update:model-value="pickModel"
            />
            <span v-if="modelError" class="text-red-700" role="alert" data-test="switch-error">
              {{ modelError }}
            </span>
          </div>
          <div v-if="modeOptions.length > 0" class="flex flex-col gap-1" data-test="mode-menu">
            <span id="session-mode-label" class="font-medium">{{ texts.modeLabel }}</span>
            <SelectMenu
              id="session-mode"
              :model-value="view.mode ?? ''"
              :options="modeOptions"
              labelledby="session-mode-label"
              @update:model-value="pickMode"
            />
            <span v-if="modeError" class="text-red-700" role="alert" data-test="switch-error">
              {{ modeError }}
            </span>
          </div>
        </div>
        <textarea
          v-model="text"
          rows="3"
          class="w-full rounded border border-slate-300 px-3 py-2"
          data-test="chat-input"
          @keydown="onKey"
        />
        <div class="flex flex-wrap items-center justify-end gap-2">
          <p v-if="sendError" class="mr-auto text-red-700" role="alert" data-test="send-error">
            {{ sendError }}
          </p>
          <p v-if="stopError" class="mr-auto text-red-700" role="alert" data-test="stop-error">
            {{ stopError }}
          </p>
          <button
            v-if="view.turnRunning"
            type="button"
            :class="button"
            :disabled="stopping"
            data-test="stop"
            @click="stop"
          >
            {{ stopping ? texts.stopping : texts.stop }}
          </button>
          <button
            type="button"
            :class="primary"
            :disabled="!canSend"
            data-test="send"
            @click="send"
          >
            {{ texts.send }}
          </button>
        </div>
      </div>
    </template>

    <div
      v-if="view !== null && !live"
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

    <ModalDialog v-if="removing" labelledby="remove-session-text" @close="removing = false">
      <p id="remove-session-text" data-test="remove-session-text">
        {{
          (live ? texts.removeLiveSessionConfirm : texts.removeSessionConfirm)(
            current.title || texts.untitled,
            current.agentName,
          )
        }}
      </p>
      <p v-if="removeError" class="mt-2 text-red-700" role="alert">{{ removeError }}</p>
      <div class="mt-4 flex justify-end gap-2">
        <button type="button" :class="button" @click="removing = false">
          {{ texts.cancel }}
        </button>
        <button
          type="button"
          :class="primary"
          data-test="confirm-remove-session"
          @click="confirmRemove"
        >
          {{ texts.remove }}
        </button>
      </div>
    </ModalDialog>
  </section>
  <p v-else data-test="session-loading">{{ texts.loading }}</p>
</template>
