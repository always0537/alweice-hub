<script setup lang="ts">
// "Add existing session": lists the sessions an agent has in its own history for a working
// folder, and puts the one picked on Hub's list. Agents that are not ready are shown but cannot
// be picked. Messages come from the core as it wrote them.
import { computed, onMounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import {
  ApiError,
  importSession,
  listAgents,
  listExisting,
  type Agent,
  type ExistingSession,
} from '../api'
import { addSession } from '../sessions'
import { texts } from '../texts'
import ModalDialog from './ModalDialog.vue'
import SelectMenu from './SelectMenu.vue'

const emit = defineEmits<{ close: [] }>()
const router = useRouter()

const agents = ref<Agent[]>([])
const agentId = ref('')
const folder = ref('')

onMounted(async () => {
  try {
    agents.value = await listAgents()
    agentId.value = agents.value.find((a) => a.status === 'ok')?.id ?? ''
  } catch {
    // Unreachable and signed out are shown by the app; the menu then stays empty.
  }
})

const agentOptions = computed(() =>
  agents.value.map((a) => ({
    value: a.id,
    label: a.status === 'ok' ? a.name : `${a.name} (${texts.status[a.status]})`,
    disabled: a.status !== 'ok',
  })),
)

// What was listed, for which agent and folder: picking a row adds it from there.
const listed = ref<{ agent: Agent; folder: string; sessions: ExistingSession[] } | null>(null)
const listing = ref(false)
const importing = ref(false)
const message = ref('')

/** The core's message; a CLI that failed to list says for which agent. */
function show(e: unknown, agent: Agent) {
  if (!(e instanceof ApiError)) return
  message.value =
    e.status === 502 && e.code === 'LIST_FAILED'
      ? texts.listFailed(agent.name, e.message)
      : e.message
}

async function list() {
  const agent = agents.value.find((a) => a.id === agentId.value)
  if (!agent || listing.value) return
  const cwd = folder.value
  listing.value = true
  message.value = ''
  listed.value = null
  try {
    const sessions = await listExisting(agent.id, cwd)
    listed.value = { agent, folder: cwd, sessions }
  } catch (e) {
    show(e, agent)
  } finally {
    listing.value = false
  }
}

async function add(found: ExistingSession) {
  const from = listed.value
  if (!from || found.added || importing.value) return
  importing.value = true
  message.value = ''
  try {
    const added = await importSession(from.agent.id, found.agentSessionId, from.folder)
    addSession(added)
    emit('close')
    await router.push(`/sessions/${encodeURIComponent(added.id)}`)
  } catch (e) {
    show(e, from.agent)
  } finally {
    importing.value = false
  }
}

function when(updatedAt: number | null): string {
  return updatedAt === null ? '' : new Date(updatedAt * 1000).toLocaleString()
}

const button = 'rounded border border-slate-300 px-3 py-1.5 hover:bg-slate-100'
const primary = 'rounded bg-slate-900 px-4 py-2 text-white disabled:opacity-60'
</script>

<template>
  <ModalDialog labelledby="add-existing-title" @close="emit('close')">
    <form class="flex flex-col gap-3" data-test="add-existing-form" @submit.prevent="list">
      <h2 id="add-existing-title" class="text-lg font-semibold">{{ texts.addExisting }}</h2>
      <div class="flex flex-col gap-1">
        <span id="add-existing-agent-label" class="font-medium">{{ texts.fieldAgent }}</span>
        <SelectMenu
          id="add-existing-agent"
          v-model="agentId"
          :options="agentOptions"
          labelledby="add-existing-agent-label"
        />
      </div>
      <div class="flex flex-col gap-1">
        <label for="add-existing-folder" class="font-medium">{{ texts.fieldWorkingFolder }}</label>
        <input
          id="add-existing-folder"
          v-model="folder"
          :placeholder="texts.workingFolderPlaceholder"
          class="rounded border border-slate-300 px-3 py-2"
        />
      </div>
      <div class="flex justify-end gap-2">
        <button type="button" :class="button" @click="emit('close')">{{ texts.close }}</button>
        <button
          type="submit"
          :class="primary"
          :disabled="listing || !agentId"
          data-test="list-existing"
        >
          {{ listing ? texts.listing : texts.listSessions }}
        </button>
      </div>

      <p v-if="message" class="text-red-700" role="alert" data-test="existing-error">
        {{ message }}
      </p>
      <template v-if="listed">
        <p v-if="listed.sessions.length === 0" data-test="no-existing">
          {{ texts.noExisting(listed.agent.name, listed.folder) }}
        </p>
        <ul v-else class="flex max-h-72 flex-col gap-1 overflow-y-auto" data-test="existing">
          <li v-for="found in listed.sessions" :key="found.agentSessionId">
            <button
              type="button"
              class="flex w-full items-center justify-between gap-3 rounded border border-slate-200 px-3 py-2 text-left hover:bg-slate-100 disabled:cursor-default disabled:text-slate-500 disabled:hover:bg-transparent"
              :disabled="found.added || importing"
              data-test="existing-session"
              @click="add(found)"
            >
              <span class="min-w-0">
                <span class="block truncate font-medium" data-test="existing-title">
                  {{ found.title || texts.untitled }}
                </span>
                <span class="block text-xs text-slate-600" data-test="existing-time">
                  {{ when(found.updatedAt) }}
                </span>
              </span>
              <span v-if="found.added" class="text-sm" data-test="existing-added">
                {{ texts.added }}
              </span>
            </button>
          </li>
        </ul>
      </template>
    </form>
  </ModalDialog>
</template>
