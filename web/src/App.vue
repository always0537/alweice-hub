<script setup lang="ts">
import { computed, onMounted, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import AddExistingDialog from './components/AddExistingDialog.vue'
import AgentSettings from './components/dialogs/AgentSettings.vue'
import EmptyState from './components/EmptyState.vue'
import NewSessionDialog from './components/NewSessionDialog.vue'
import Sidebar from './components/sidebar/Sidebar.vue'
import Btn from './components/ui/Btn.vue'
import Icon from './components/ui/Icon.vue'
import Tooltip from './components/ui/Tooltip.vue'
import { eventsState } from './events'
import { session } from './session'
import { sessionsState, watchSignIn } from './sessions'
import { loadState } from './state'
import { texts } from './texts'
import { closeDialog, setDrawer, setUiRouter, ui } from './ui'
import { useSidebarLayout } from './useSidebarLayout'

const router = useRouter()
const route = useRoute()
setUiRouter(router)

const { width, collapsed } = useSidebarLayout()

/** Signed-in users belong on the app's pages, everyone else on /login. */
function placeByState() {
  if (session.phase !== 'ready') return
  if (!session.signedIn && route.path !== '/login') router.replace('/login')
  else if (session.signedIn && route.path === '/login') router.replace('/')
}

/** Signed in and the core answering: the sidebar and the conversation area. */
const workspace = computed(
  () => session.phase === 'ready' && session.signedIn && route.path !== '/login',
)

const sessionId = computed(() =>
  route.path.startsWith('/sessions/') ? String(route.params.id) : null,
)

/**
 * What the conversation area shows: the empty state on / and for an address whose conversation
 * is not on the list (the address stays as it is), Loading… until the list is there, otherwise
 * the page of the address.
 */
const content = computed(() => {
  if (route.path === '/') return 'empty'
  if (sessionId.value === null) return 'page'
  const list = sessionsState.sessions
  if (list === null) return 'loading'
  return list.some((s) => s.id === sessionId.value) ? 'page' : 'empty'
})

watch(() => [session.phase, session.signedIn, route.path], placeByState)
// Picking a conversation on a narrow screen closes the drawer it was picked in.
watch(
  () => route.fullPath,
  () => setDrawer(false),
)
watchSignIn()
onMounted(async () => {
  await router.isReady()
  await loadState()
})
</script>

<template>
  <div
    v-if="workspace"
    class="grid h-dvh grid-cols-[minmax(0,1fr)] bg-bg text-fg md:grid-cols-(--rail-cols)"
    :style="{ '--rail-cols': collapsed ? 'minmax(0,1fr)' : `${width}px minmax(0,1fr)` }"
  >
    <Sidebar
      v-model:width="width"
      class="max-md:fixed max-md:inset-y-0 max-md:left-0 max-md:z-30 max-md:w-[min(300px,86vw)] max-md:shadow-drawer motion-safe:max-md:transition-[translate,visibility] motion-safe:max-md:duration-200"
      :class="[ui.drawer ? '' : 'max-md:invisible max-md:-translate-x-full', collapsed ? 'md:hidden' : '']"
      @collapse="collapsed = true"
    />
    <div
      v-if="ui.drawer"
      class="fixed inset-0 z-[25] bg-scrim md:hidden"
      aria-hidden="true"
      data-test="scrim"
      @click="setDrawer(false)"
    />
    <button
      v-if="collapsed"
      type="button"
      class="fixed top-2.5 left-2.5 z-20 inline-grid size-8 place-items-center rounded-lg border border-line bg-surface text-muted shadow-sm hover:bg-surface-hover hover:text-fg max-md:hidden"
      :aria-label="texts.showSidebar"
      :data-tip="texts.showSidebar"
      data-test="show-sidebar"
      @click="collapsed = false"
    >
      <Icon name="sidebar" />
    </button>

    <main class="flex min-h-0 min-w-0 flex-col" data-test="content">
      <p
        v-if="eventsState.reconnecting"
        role="status"
        class="shrink-0 border-b border-error-border bg-error-tint px-4 py-1.5 text-center text-[13px] text-error"
        data-test="reconnecting"
      >
        {{ texts.connectionLost }}
      </p>
      <div class="flex shrink-0 items-center px-2 pt-2 md:hidden">
        <button
          type="button"
          class="inline-grid size-[30px] place-items-center rounded-lg text-muted hover:bg-sunken hover:text-fg"
          :aria-label="texts.openConversationList"
          :data-tip="texts.openConversationList"
          data-test="open-list"
          @click="setDrawer(true)"
        >
          <Icon name="menu" />
        </button>
      </div>
      <div class="min-h-0 flex-1 overflow-y-auto">
        <EmptyState v-if="content === 'empty'" />
        <p v-else-if="content === 'loading'" class="p-6 text-[13.5px] text-muted" data-test="content-loading">
          {{ texts.loading }}
        </p>
        <!-- Temporary: the old agent page and conversation keep their own (slate) colors on a
             light background until PRD07-S5 (agent page) and PRD07-S7 (conversation) replace them. -->
        <div v-else class="min-h-full bg-white text-slate-900 [color-scheme:light]" data-test="legacy-page">
          <div class="mx-auto max-w-3xl px-6 py-8">
            <RouterView />
          </div>
        </div>
      </div>
    </main>

    <AgentSettings v-if="ui.dialog === 'agentSettings'" @close="closeDialog()" />
    <!-- Temporary: the old dialogs keep their own colors too, until PRD07-S5 replaces them. -->
    <div
      v-else-if="ui.dialog !== 'none'"
      class="contents text-slate-900 [color-scheme:light]"
    >
      <NewSessionDialog
        v-if="ui.dialog === 'newConversation'"
        :preset-cwd="ui.preset?.cwd"
        @close="closeDialog()"
      />
      <AddExistingDialog v-else-if="ui.dialog === 'addExisting'" @close="closeDialog()" />
    </div>
    <Tooltip />
  </div>
  <main v-else class="mx-auto max-w-xl px-6 py-10">
    <p class="mb-8 text-sm font-semibold tracking-wide text-muted uppercase">
      {{ texts.appName }}
    </p>
    <p v-if="session.phase === 'loading'" data-test="loading">{{ texts.loading }}</p>
    <div v-else-if="session.phase === 'unreachable'" data-test="unreachable">
      <p>{{ texts.unreachable }}</p>
      <Btn class="mt-4" @click="loadState()">{{ texts.retry }}</Btn>
    </div>
    <p v-else-if="session.phase === 'mismatch'" data-test="mismatch">{{ texts.mismatch }}</p>
    <RouterView v-else />
  </main>
</template>
