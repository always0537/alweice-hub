<script setup lang="ts">
import { computed, onMounted, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import SessionSidebar from './components/SessionSidebar.vue'
import SessionTabs from './components/SessionTabs.vue'
import { eventsState } from './events'
import { session } from './session'
import { watchSignIn } from './sessions'
import { loadState } from './state'
import { texts } from './texts'

const router = useRouter()
const route = useRoute()

/** Signed-in users belong on the app's pages, everyone else on /login. */
function placeByState() {
  if (session.phase !== 'ready') return
  if (!session.signedIn && route.path !== '/login') router.replace('/login')
  else if (session.signedIn && route.path === '/login') router.replace('/agents')
}

/** Signed in and the core answering: the sidebar, the tabs and the page beside them. */
const workspace = computed(
  () => session.phase === 'ready' && session.signedIn && route.path !== '/login',
)

watch(() => [session.phase, session.signedIn, route.path], placeByState)
watchSignIn()
onMounted(async () => {
  await router.isReady()
  await loadState()
})
</script>

<template>
  <div v-if="workspace" class="flex h-screen flex-col text-slate-900">
    <p
      v-if="eventsState.reconnecting"
      role="status"
      class="shrink-0 bg-amber-100 px-4 py-1.5 text-center text-sm text-amber-900"
      data-test="reconnecting"
    >
      {{ texts.reconnecting }}
    </p>
    <div class="flex min-h-0 flex-1">
      <SessionSidebar />
      <div class="flex min-w-0 flex-1 flex-col">
        <SessionTabs />
        <main class="flex-1 overflow-y-auto px-6 py-8" data-test="content">
          <div class="mx-auto max-w-3xl">
            <RouterView />
          </div>
        </main>
      </div>
    </div>
  </div>
  <main v-else class="mx-auto max-w-xl px-6 py-10 text-slate-900">
    <p class="mb-8 text-sm font-semibold tracking-wide text-slate-500 uppercase">
      {{ texts.appName }}
    </p>
    <p v-if="session.phase === 'loading'" data-test="loading">{{ texts.loading }}</p>
    <div v-else-if="session.phase === 'unreachable'" data-test="unreachable">
      <p>{{ texts.unreachable }}</p>
      <button
        type="button"
        class="mt-4 rounded border border-slate-300 px-3 py-1.5 hover:bg-slate-100"
        @click="loadState()"
      >
        {{ texts.retry }}
      </button>
    </div>
    <p v-else-if="session.phase === 'mismatch'" data-test="mismatch">{{ texts.mismatch }}</p>
    <RouterView v-else />
  </main>
</template>
