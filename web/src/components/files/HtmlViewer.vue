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
// With `doc`, the file being edited (PRD-40), the page is what the editor has, saved or not: the
// core is given that text for the address before the page loads from it, or the page would first
// show what is on the disk; so also for each new address and each new `rev`. `version` means
// nothing then, and the app does not turn to "Can't reach" for this.
//
// Deliberately not kept: where the page was scrolled to before another tab was shown. Showing
// another tab unmounts this viewer, and the page runs in an origin of its own, so nothing out
// here can read how far it was scrolled.
import { onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { ApiError } from '../../api'
import { putViewText, renewViewToken, viewToken } from '../../files/api'
import type { EditDoc } from '../../files/edit/edits'
import { baseName } from '../../files/path'
import type { ViewerProps } from '../../files/viewers'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'

const props = defineProps<ViewerProps & { doc?: EditDoc }>()
const quiet = props.doc !== undefined

// No allow-same-origin: with it the page would share the Hub's origin, and its scripts could read
// the sign-in cookie and call the Hub's API. No allow-top-navigation: with it the page could send
// the Hub's own window elsewhere.
const SANDBOX = 'allow-scripts allow-popups allow-popups-to-escape-sandbox'

type Renewed = 'ok' | 'reissued' | 'failed'
type Address = { token: string; url: string }

const token = ref<string | null>(null)
const url = ref<string | null>(null)
/** Bumped to load the page again: a new key gives a new frame, which loads from the start. */
const loadSeq = ref(0)
const failed = ref(false)
let renewing: Promise<Renewed> | null = null
let timer: ReturnType<typeof setInterval> | null = null
let gone = false

const isTokenGone = (e: unknown) => e instanceof ApiError && e.code === 'VIEW_TOKEN_GONE'

/** The `rev` of `doc` that the page shown has; not of a text that did not get to the core. */
let sentRev = -1

/** Gives the core the text of `doc`; again when it was replaced meanwhile. */
async function sendText(doc: EditDoc, to: string) {
  let rev: number
  do {
    rev = doc.rev
    await putViewText(to, doc.text())
  } while (!gone && doc.state !== null && doc.rev !== rev)
  sentRev = rev
}

/**
 * An address ready to load from: `have`, or a new one without it or once it is gone (one more
 * time only); `null` when it cannot be had.
 */
async function ready(have: Address | null): Promise<Address | null> {
  const { doc } = props
  let at = have
  for (let last = false; ; last = true) {
    try {
      at ??= await viewToken(props.machine, props.path, quiet)
      if (gone) return null
      if (doc) await sendText(doc, at.token)
      return at
    } catch (e) {
      if (last || gone || !isTokenGone(e)) return null
      at = null
    }
  }
}

/**
 * What was asked for last. One goes at a time: two texts on their way could arrive in either order.
 */
let turn: Promise<unknown> = Promise.resolve()
function inTurn<T>(task: () => Promise<T>): Promise<T> {
  const done = turn.then(task)
  turn = done.catch(() => {})
  return done
}

function show(got: Address) {
  token.value = got.token
  url.value = got.url
  loadSeq.value += 1
}

async function issue() {
  const got = await ready(null)
  if (gone) return
  if (!got) {
    failed.value = true
    return
  }
  show(got)
  timer ??= setInterval(() => void renew(), RENEW_MS)
}

async function renewOnce(): Promise<Renewed> {
  if (token.value === null || gone) return 'failed'
  try {
    await renewViewToken(token.value, quiet)
    return 'ok'
  } catch (e) {
    if (gone || !isTokenGone(e)) return 'failed'
    // A new address that cannot be had leaves the page as it is: the next renewal tries again.
    const got = await ready(null)
    if (gone || !got) return 'failed'
    show(got)
    return 'reissued'
  }
}

function renew(): Promise<Renewed> {
  if (token.value === null || gone) return Promise.resolve('failed')
  renewing ??= inTurn(renewOnce).finally(() => {
    renewing = null
  })
  return renewing
}

watch(
  () => props.version,
  async () => {
    if (props.doc || token.value === null) return
    const result = await renew()
    if (gone || result === 'reissued') return
    loadSeq.value += 1
  },
)

/** Loads the page again with the text of `doc`, unless what went before sent that already. */
async function update() {
  const { doc } = props
  if (gone || !doc || doc.state === null || doc.rev === sentRev) return
  if (token.value === null || url.value === null) return
  const got = await ready({ token: token.value, url: url.value })
  if (gone) return
  if (got) {
    show(got)
    return
  }
  // What was shown is not what the file is any more.
  token.value = null
  url.value = null
  failed.value = true
}

watch(
  () => props.doc?.rev,
  () => void inTurn(update),
)

function onVisibility() {
  if (document.visibilityState === 'visible') void renew()
}

function retry() {
  failed.value = false
  void inTurn(issue)
}

onMounted(() => {
  document.addEventListener('visibilitychange', onVisibility)
  void inTurn(issue)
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
