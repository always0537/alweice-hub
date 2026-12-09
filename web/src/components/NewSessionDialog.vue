<script setup lang="ts">
// "New session": starts an agent's CLI in a working folder with a first message, then opens the
// session. Agents that are not ready are shown but cannot be picked. Starting may take a while
// (the core waits for the agent); the button stays disabled until the answer, since sending
// twice would start two sessions. Messages come from the core as it wrote them.
import { computed, onMounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import { ApiError, createSession, listAgents, type Agent } from '../api'
import { addSession } from '../sessions'
import { texts } from '../texts'
import ModalDialog from './ModalDialog.vue'
import SelectMenu from './SelectMenu.vue'

// A working folder to start with (the sidebar's folder +); it can still be changed here.
const { presetCwd = '' } = defineProps<{ presetCwd?: string }>()
const emit = defineEmits<{ close: [] }>()
const router = useRouter()

// `null` while the agents are on their way.
const agents = ref<Agent[] | null>(null)
const agentId = ref('')
const folder = ref(presetCwd)
const text = ref('')

onMounted(async () => {
  try {
    agents.value = await listAgents()
    agentId.value = agents.value.find((a) => a.status === 'ok')?.id ?? ''
  } catch {
    // Unreachable and signed out are shown by the app.
  }
})

const agentOptions = computed(() =>
  (agents.value ?? []).map((a) => ({
    value: a.id,
    label: a.status === 'ok' ? a.name : `${a.name} (${texts.status[a.status]})`,
    disabled: a.status !== 'ok',
  })),
)
const noneAvailable = computed(
  () => agents.value !== null && !agents.value.some((a) => a.status === 'ok'),
)

const starting = ref(false)
const message = ref('')
const canStart = computed(() => !starting.value && agentId.value !== '' && text.value.trim() !== '')

async function start() {
  if (!canStart.value) return
  starting.value = true
  message.value = ''
  try {
    const started = await createSession(agentId.value, folder.value, text.value)
    addSession(started)
    emit('close')
    await router.push(`/sessions/${encodeURIComponent(started.id)}`)
  } catch (e) {
    // What was typed stays, to fix and start again.
    if (e instanceof ApiError) message.value = texts.couldntStart(e.message)
  } finally {
    starting.value = false
  }
}

const button = 'rounded border border-slate-300 px-3 py-1.5 hover:bg-slate-100'
const primary = 'rounded bg-slate-900 px-4 py-2 text-white disabled:opacity-60'
</script>

<template>
  <ModalDialog labelledby="new-session-title" @close="emit('close')">
    <form class="flex flex-col gap-3" data-test="new-session-form" @submit.prevent="start">
      <h2 id="new-session-title" class="text-lg font-semibold">{{ texts.newSession }}</h2>
      <template v-if="noneAvailable">
        <div data-test="no-available-agents">
          <p>{{ texts.noAvailableAgents }}</p>
          <RouterLink to="/agents" class="text-slate-900 underline" @click="emit('close')">
            {{ texts.agentsTitle }}
          </RouterLink>
        </div>
        <div class="flex justify-end">
          <button type="button" :class="button" @click="emit('close')">{{ texts.cancel }}</button>
        </div>
      </template>
      <template v-else>
        <div class="flex flex-col gap-1">
          <span id="new-session-agent-label" class="font-medium">{{ texts.fieldAgent }}</span>
          <SelectMenu
            id="new-session-agent"
            v-model="agentId"
            :options="agentOptions"
            labelledby="new-session-agent-label"
          />
        </div>
        <div class="flex flex-col gap-1">
          <label for="new-session-folder" class="font-medium">{{ texts.fieldWorkingFolder }}</label>
          <input
            id="new-session-folder"
            v-model="folder"
            :placeholder="texts.workingFolderPlaceholder"
            class="rounded border border-slate-300 px-3 py-2"
          />
        </div>
        <div class="flex flex-col gap-1">
          <label for="new-session-text" class="font-medium">{{ texts.firstMessage }}</label>
          <textarea
            id="new-session-text"
            v-model="text"
            rows="4"
            class="rounded border border-slate-300 px-3 py-2"
          />
        </div>
        <div class="flex justify-end gap-2">
          <button type="button" :class="button" @click="emit('close')">{{ texts.cancel }}</button>
          <button type="submit" :class="primary" :disabled="!canStart" data-test="start-session">
            {{ starting ? texts.starting : texts.start }}
          </button>
        </div>
        <p v-if="message" class="text-red-700" role="alert" data-test="start-error">
          {{ message }}
        </p>
      </template>
    </form>
  </ModalDialog>
</template>
