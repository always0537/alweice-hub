<script setup lang="ts">
// One session, read-only: what it is, its conversation as the agent's history holds it now, a
// way to copy its id for the agent's own CLI, and Remove. Nothing goes below the conversation.
// Everything from the history is shown as text, never as HTML.
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import { ApiError, deleteSession, getItems, type ItemsView } from '../api'
import ModalDialog from '../components/ModalDialog.vue'
import { removeSessions, replaceSession, sessionsState } from '../sessions'
import { texts } from '../texts'

const route = useRoute()
const id = computed(() => String(route.params.id))
const current = computed(() => sessionsState.sessions?.find((s) => s.id === id.value) ?? null)

// The conversation; `null` while it is read.
const view = ref<ItemsView | null>(null)
let reading = 0

async function read(sessionId: string) {
  const mine = ++reading
  view.value = null
  try {
    const answer = await getItems(sessionId)
    if (mine !== reading) return
    view.value = answer
    // The history may hold a newer title and time than the list.
    replaceSession(answer.session)
  } catch (e) {
    if (mine !== reading) return
    // Removed in another window: take it off this one too.
    if (e instanceof ApiError && e.status === 404) removeSessions([sessionId])
    // Unreachable is already on screen.
  }
}

// Read once the session is known to be on the list (after a reload the list may still be on its
// way), and again whenever the address moves to another session.
watch(
  () => (current.value ? id.value : null),
  (sessionId) => {
    if (sessionId !== null) read(sessionId)
  },
  { immediate: true },
)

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

onBeforeUnmount(() => clearTimeout(copyTimer))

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

const button = 'rounded border border-slate-300 px-3 py-1.5 hover:bg-slate-100'
const smallButton = 'rounded border border-slate-300 px-2 py-1 text-sm hover:bg-slate-100'
const primary = 'rounded bg-slate-900 px-4 py-2 text-white disabled:opacity-60'
</script>

<template>
  <section v-if="current" class="flex flex-col gap-6">
    <header class="flex flex-col gap-2 border-b border-slate-200 pb-4" data-test="session-header">
      <div class="flex items-start justify-between gap-4">
        <h1 class="text-2xl font-semibold break-words" data-test="session-heading">
          {{ current.title || texts.untitled }}
        </h1>
        <button type="button" :class="button" data-test="remove-session" @click="askRemove">
          {{ texts.remove }}
        </button>
      </div>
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
        <p
          v-if="item.type === 'user'"
          class="ml-auto max-w-[85%] rounded-lg bg-slate-900 px-3 py-2 whitespace-pre-wrap text-white"
          data-test="item-text"
        >
          {{ item.text }}
        </p>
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
      </li>
    </ol>

    <ModalDialog v-if="removing" labelledby="remove-session-text" @close="removing = false">
      <p id="remove-session-text" data-test="remove-session-text">
        {{ texts.removeSessionConfirm(current.title || texts.untitled, current.agentName) }}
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
