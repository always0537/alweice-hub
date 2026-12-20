<script lang="ts">
/** How often the preview address is renewed; the core forgets one not renewed for 120 s. */
export const RENEW_MS = 60_000
</script>

<script setup lang="ts">
// An html file as a browser opening it would show it, in a sandboxed frame loaded from a
// short-lived preview address the core gives out. The address stops working once it has not been
// renewed for a while, so it is renewed while this viewer is mounted, and a new one is asked for
// once the core says the old one is gone.
//
// Deliberately not kept: where the page was scrolled to before another tab was shown. Showing
// another tab unmounts this viewer, and the page runs in an origin of its own, so nothing out
// here can read how far it was scrolled.
import { onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { ApiError } from '../../api'
import { renewViewToken, viewToken } from '../../files/api'
import { baseName } from '../../files/path'
import type { ViewerProps } from '../../files/viewers'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'

const props = defineProps<ViewerProps>()

// No allow-same-origin: with it the page would share the Hub's origin, and its scripts could read
// the sign-in cookie and call the Hub's API. No allow-top-navigation: with it the page could send
// the Hub's own window elsewhere.
const SANDBOX = 'allow-scripts allow-popups allow-popups-to-escape-sandbox'

type Renewed = 'ok' | 'reissued' | 'failed'

const token = ref<string | null>(null)
const url = ref<string | null>(null)
/** Bumped to load the page again: a new key gives a new frame, which loads from the start. */
const loadSeq = ref(0)
const failed = ref(false)
let renewing: Promise<Renewed> | null = null
let timer: ReturnType<typeof setInterval> | null = null
let gone = false

async function newToken(): Promise<{ token: string; url: string } | null> {
  try {
    return await viewToken(props.machine, props.path)
  } catch {
    return null
  }
}

function show(got: { token: string; url: string }) {
  token.value = got.token
  url.value = got.url
  loadSeq.value += 1
}

async function issue() {
  const got = await newToken()
  if (gone) return
  if (!got) {
    failed.value = true
    return
  }
  show(got)
  timer ??= setInterval(() => void renew(), RENEW_MS)
}

async function renewOnce(t: string): Promise<Renewed> {
  try {
    await renewViewToken(t)
    return 'ok'
  } catch (e) {
    if (gone || !(e instanceof ApiError && e.code === 'VIEW_TOKEN_GONE')) return 'failed'
    // A new address that cannot be had leaves the page as it is: the next renewal tries again.
    const got = await newToken()
    if (gone || !got) return 'failed'
    show(got)
    return 'reissued'
  }
}

function renew(): Promise<Renewed> {
  if (token.value === null || gone) return Promise.resolve('failed')
  renewing ??= renewOnce(token.value).finally(() => {
    renewing = null
  })
  return renewing
}

watch(
  () => props.version,
  async () => {
    if (token.value === null) return
    const result = await renew()
    if (gone || result === 'reissued') return
    loadSeq.value += 1
  },
)

function onVisibility() {
  if (document.visibilityState === 'visible') void renew()
}

function retry() {
  failed.value = false
  void issue()
}

onMounted(() => {
  document.addEventListener('visibilitychange', onVisibility)
  void issue()
})

onBeforeUnmount(() => {
  gone = true
  if (timer !== null) clearInterval(timer)
  document.removeEventListener('visibilitychange', onVisibility)
})
</script>

<template>
  <div class="flex min-h-0 flex-1 flex-col" data-test="html-viewer">
    <!-- White like a browser's own page, in either theme: a page that sets no background would
         otherwise show the dark theme through it. The palette has no fixed white, hence #fff. -->
    <iframe
      v-if="url !== null"
      :key="loadSeq"
      :data-load="loadSeq"
      :src="url"
      :title="baseName(machine, path)"
      :sandbox="SANDBOX"
      class="min-h-0 w-full flex-1 border-0 bg-[#fff]"
      data-test="html-frame"
    />
    <div v-else class="min-h-0 flex-1 overflow-y-auto p-6 text-[13.5px] text-muted">
      <template v-if="failed">
        <p data-test="viewer-error">{{ texts.fileUnreadable }}</p>
        <Btn class="mt-4" data-test="viewer-retry" @click="retry">{{ texts.retry }}</Btn>
      </template>
      <p v-else data-test="html-loading">{{ texts.loading }}</p>
    </div>
  </div>
</template>
