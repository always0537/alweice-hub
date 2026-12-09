<script setup lang="ts">
// The tab bar. The address decides the current session: going to /sessions/:id opens its tab,
// and an id that is not (or no longer) on the list leaves for the last open tab, or the agent
// page when none is left.
import { computed, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { closeTab, openTab, sessionsState } from '../sessions'
import { texts } from '../texts'

const route = useRoute()
const router = useRouter()

const currentId = computed(() =>
  route.path.startsWith('/sessions/') ? String(route.params.id) : null,
)

const tabs = computed(() =>
  sessionsState.tabs.flatMap((id) => {
    const s = sessionsState.sessions?.find((o) => o.id === id)
    return s ? [s] : []
  }),
)

/** Where to go when the current session's tab goes away. */
function elsewhere(leaving: string): string {
  const rest = sessionsState.tabs.filter((t) => t !== leaving)
  const last = rest[rest.length - 1]
  return last === undefined ? '/agents' : `/sessions/${encodeURIComponent(last)}`
}

watch(
  () => [currentId.value, sessionsState.sessions] as const,
  ([id, sessions]) => {
    if (id === null || sessions === null) return
    if (sessions.some((s) => s.id === id)) openTab(id)
    else router.replace(elsewhere(id))
  },
  { immediate: true },
)

function close(id: string) {
  const target = id === currentId.value ? elsewhere(id) : null
  closeTab(id)
  if (target) router.push(target)
}
</script>

<template>
  <nav
    class="flex min-h-11 shrink-0 items-end gap-1 overflow-x-auto border-b border-slate-200 px-2 pt-2"
    data-test="tabs"
  >
    <div
      v-for="s in tabs"
      :key="s.id"
      :class="[
        'flex max-w-56 items-center gap-1 rounded-t border border-b-0 px-2 py-1 text-sm',
        s.id === currentId
          ? 'border-slate-300 bg-white font-medium'
          : 'border-transparent bg-slate-100',
      ]"
      data-test="tab"
    >
      <RouterLink
        :to="`/sessions/${encodeURIComponent(s.id)}`"
        :aria-current="s.id === currentId ? 'page' : undefined"
        class="truncate"
        data-test="tab-title"
      >
        {{ s.title || texts.untitled }}
      </RouterLink>
      <button
        type="button"
        :aria-label="texts.closeTab"
        :title="texts.closeTab"
        class="rounded px-1 text-slate-500 hover:bg-slate-200"
        data-test="close-tab"
        @click="close(s.id)"
      >
        <span aria-hidden="true">{{ texts.closeMark }}</span>
      </button>
    </div>
  </nav>
</template>
