<script setup lang="ts">
// The sidebar: every session on Hub's list, running ones first, then newest change first; one
// that waits for an answer says so, and one that is not running is greyed. Clicking one opens it
// in a tab (the tab bar follows the address).
import { computed, ref } from 'vue'
import { useRoute } from 'vue-router'
import { sessionsState } from '../sessions'
import AddExistingDialog from './AddExistingDialog.vue'
import NewSessionDialog from './NewSessionDialog.vue'
import { texts } from '../texts'

const route = useRoute()
const currentId = computed(() =>
  route.path.startsWith('/sessions/') ? String(route.params.id) : null,
)

const adding = ref(false)
const starting = ref(false)

const smallButton = 'rounded border border-slate-300 px-2 py-1 text-sm hover:bg-slate-100'
</script>

<template>
  <aside
    :aria-label="texts.sessions"
    class="flex w-72 shrink-0 flex-col gap-3 overflow-y-auto border-r border-slate-200 bg-slate-50 p-4"
    data-test="sidebar"
  >
    <div class="flex items-baseline justify-between">
      <p class="text-sm font-semibold tracking-wide text-slate-500 uppercase">
        {{ texts.appName }}
      </p>
      <RouterLink to="/agents" class="text-sm underline" data-test="agents-link">
        {{ texts.agentsTitle }}
      </RouterLink>
    </div>
    <div class="flex flex-wrap gap-2">
      <button type="button" :class="smallButton" data-test="add-existing" @click="adding = true">
        {{ texts.addExisting }}
      </button>
      <button type="button" :class="smallButton" data-test="new-session" @click="starting = true">
        {{ texts.newSession }}
      </button>
    </div>

    <div v-if="sessionsState.hasAgents === false" data-test="register-first" class="text-sm">
      <p>{{ texts.registerFirst }}</p>
      <RouterLink to="/agents" class="text-slate-900 underline">{{ texts.agentsTitle }}</RouterLink>
    </div>
    <p
      v-else-if="sessionsState.sessions === null || sessionsState.hasAgents === null"
      class="text-sm"
      data-test="sessions-loading"
    >
      {{ texts.loading }}
    </p>
    <div v-else-if="sessionsState.sessions.length === 0" data-test="no-sessions" class="text-sm">
      <p>{{ texts.noSessions }}</p>
      <div class="mt-2 flex flex-wrap gap-2">
        <button type="button" :class="smallButton" @click="adding = true">
          {{ texts.addExisting }}
        </button>
        <button type="button" :class="smallButton" @click="starting = true">
          {{ texts.newSession }}
        </button>
      </div>
    </div>
    <ul v-else class="flex flex-col gap-1">
      <li v-for="s in sessionsState.sessions" :key="s.id">
        <RouterLink
          :to="`/sessions/${encodeURIComponent(s.id)}`"
          :aria-current="s.id === currentId ? 'page' : undefined"
          :class="[
            'block rounded px-2 py-1.5 hover:bg-slate-200',
            s.id === currentId ? 'bg-slate-200' : '',
            s.state === 'ended' ? 'text-slate-500' : '',
          ]"
          :data-state="s.state"
          data-test="session"
        >
          <span class="flex items-baseline justify-between gap-2">
            <span class="truncate font-medium" data-test="session-title">
              {{ s.title || texts.untitled }}
            </span>
            <span
              v-if="s.state === 'waiting'"
              class="shrink-0 rounded bg-amber-100 px-1.5 text-xs text-amber-900"
              data-test="session-waiting"
            >
              {{ texts.waiting }}
            </span>
          </span>
          <span
            :class="['block truncate text-xs', s.state === 'ended' ? 'text-slate-400' : 'text-slate-600']"
            data-test="session-agent"
          >
            {{ s.agentName }}
          </span>
          <span class="block truncate text-xs text-slate-500" data-test="session-cwd">
            {{ s.cwd }}
          </span>
        </RouterLink>
      </li>
    </ul>
    <AddExistingDialog v-if="adding" @close="adding = false" />
    <NewSessionDialog v-if="starting" @close="starting = false" />
  </aside>
</template>
