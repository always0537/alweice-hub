<script setup lang="ts">
import { computed, inject, nextTick, onBeforeUnmount, onMounted, ref, useTemplateRef, watch } from 'vue'
import { ApiError, getPicture, getViewPass, machinePath, reasonOf, type ToolItem } from '../../api'
import { eventsState } from '../../events'
import { texts } from '../../texts'
import { touchPrimary } from '../../touch'
import PictureEnlarged from './PictureEnlarged.vue'
import PictureFrame from './PictureFrame.vue'
import ToolCard from './ToolCard.vue'
import { MAX_HEIGHT_PART, PLACEHOLDER_PX } from './picture'
import { useMachine } from './machine'
import { pictureScrollKey } from './scroll'
import { useLoadingText } from './usePictureFrame'

const props = defineProps<{
  tool: ToolItem & { picture: { id: string; path: string; title: string | null } }
  live: boolean
  index?: number
}>()
const machine = useMachine()

type State =
  | { kind: 'checking' }
  | { kind: 'present' }
  | { kind: 'expired' }
  | { kind: 'failed'; message: string }
  | { kind: 'unavailable' }

const id = computed(() => props.tool.picture.id)
const title = computed(() => props.tool.target ?? props.tool.title)
const state = ref<State>({ kind: 'checking' })
let unreached = false

const scroll = inject(pictureScrollKey, null)
const card = useTemplateRef<HTMLElement>('card')
const enlargeBtn = useTemplateRef<HTMLButtonElement>('enlargeBtn')

function max(): number {
  const area = scroll?.scroller.value?.clientHeight || window.innerHeight
  return Math.floor(area * MAX_HEIGHT_PART)
}

const ready = ref(false)
const loadingText = useLoadingText()
const frameHeight = ref(PLACEHOLDER_PX)
const enlarged = ref(false)

async function relayout(change: () => void) {
  const el = card.value
  const area = scroll?.scroller.value ?? null
  const before = el?.getBoundingClientRect()
  const above = !!(before && area && before.bottom <= area.getBoundingClientRect().top)
  change()
  await nextTick()
  if (!scroll || !area || !el || !before) return
  if (!scroll.scrolledUp.value) scroll.toBottom()
  // Chromium may already have kept its place (scroll anchoring); WebKit does not.
  else if (above) area.scrollTop += el.getBoundingClientRect().bottom - before.bottom
}

async function check() {
  unreached = false
  let next: State
  try {
    next = (await getPicture(id.value, machine.value)) === 'present' ? { kind: 'present' } : { kind: 'expired' }
  } catch (e) {
    if (e instanceof ApiError) next = { kind: 'failed', message: e.message }
    else {
      unreached = true
      return
    }
  }
  if (state.value.kind !== 'checking') return
  void relayout(() => (state.value = next))
}

onMounted(check)
watch(
  () => eventsState.reconnecting,
  (now) => {
    if (!now && unreached && state.value.kind === 'checking') void check()
  },
)

function onReady() {
  void relayout(() => (ready.value = true))
}

function onHeight(h: number) {
  if (!ready.value) frameHeight.value = h
  else void relayout(() => (frameHeight.value = h))
}

function onNavigated() {
  enlarged.value = false
  void relayout(() => (state.value = { kind: 'unavailable' }))
}

const failedTool = computed<ToolItem>(() => ({
  ...props.tool,
  ok: false,
  output: state.value.kind === 'failed' ? state.value.message : null,
}))

const KEEP_BLOCKED_MS = 100_000

const onTouch = touchPrimary()
const pagePath = computed(() =>
  machinePath(machine.value, `/api/pictures/${encodeURIComponent(id.value)}/view`),
)
const opening = ref(false)
const openNote = ref<string | null>(null)
let blocked: { url: string; until: number } | null = null
let unmounted = false
onBeforeUnmount(() => (unmounted = true))

function setOpenNote(note: string | null) {
  if (note !== openNote.value) void relayout(() => (openNote.value = note))
}

function openTab(page: { url: string; until: number }) {
  // With `noopener` among the features, window.open returns null even when the tab opened.
  const tab = window.open(page.url, '_blank')
  if (tab) tab.opener = null
  blocked = tab ? null : page
  setOpenNote(tab ? null : texts.pictureOpenAgain)
}

const canOpen = () => !unmounted && state.value.kind === 'present'

async function askForPage() {
  if ((await getPicture(id.value, machine.value)) === 'expired') {
    if (canOpen()) void relayout(() => (state.value = { kind: 'expired' }))
    return
  }
  if (!canOpen()) return
  const path = pagePath.value
  const pass = await getViewPass(path)
  if (canOpen()) openTab({ url: `${path}?pass=${pass}`, until: Date.now() + KEEP_BLOCKED_MS })
}

async function openWithPass() {
  if (opening.value) return
  if (blocked && Date.now() < blocked.until) {
    openTab(blocked)
    return
  }
  blocked = null
  opening.value = true
  try {
    await askForPage()
  } catch (e) {
    setOpenNote(reasonOf(e))
  } finally {
    opening.value = false
  }
}

async function closeEnlarged() {
  if (!enlarged.value) return
  enlarged.value = false
  await nextTick()
  enlargeBtn.value?.focus({ preventScroll: true })
}

const boxHeight = computed(() => (ready.value ? frameHeight.value : PLACEHOLDER_PX))
const action =
  'inline-flex min-h-11 min-w-11 items-center justify-center rounded-md px-2 text-[12.5px] text-faint hover:text-fg focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none -my-2.5'
</script>

<template>
  <ToolCard v-if="state.kind === 'failed'" :tool="failedTool" :live="live" :index="index" />
  <div v-else ref="card" class="min-w-0" :data-state="state.kind" data-test="picture-card">
    <p
      v-if="state.kind === 'unavailable'"
      class="min-h-[26px] text-[13.5px] text-faint"
      data-test="picture-unavailable"
    >{{ texts.pictureUnavailable }}</p>
    <div v-else class="overflow-hidden rounded-lg border border-line">
      <div class="flex min-h-[34px] items-center gap-1 border-b border-line bg-surface px-3">
        <span
          class="min-w-0 flex-1 truncate text-[13.5px] text-fg-2"
          :data-tip="title"
          data-test="picture-title"
          data-find
        >{{ title }}</span>
        <template v-if="state.kind === 'present'">
          <button
            ref="enlargeBtn"
            type="button"
            :class="action"
            data-test="picture-enlarge"
            @click="enlarged = true"
          >{{ texts.pictureEnlarge }}</button>
          <button
            v-if="onTouch"
            type="button"
            :class="action"
            class="disabled:opacity-40"
            :disabled="opening"
            data-test="picture-open"
            @click="openWithPass"
          >{{ texts.pictureOpenInNewTab }}</button>
          <a
            v-else
            :href="pagePath"
            target="_blank"
            rel="noopener noreferrer"
            :class="action"
            data-test="picture-open"
          >{{ texts.pictureOpenInNewTab }}</a>
        </template>
      </div>
      <p
        v-if="openNote !== null && state.kind === 'present'"
        class="border-b border-line px-3 py-2 text-[13.5px] text-fg-2"
        role="status"
        data-test="picture-open-note"
      >{{ openNote }}</p>
      <div
        v-if="state.kind === 'expired'"
        class="flex flex-col gap-1 px-3 py-2.5 text-[13.5px]"
        data-test="picture-expired"
      >
        <p class="text-fg-2">{{ texts.pictureExpired }}</p>
        <p class="font-mono text-[12.5px] break-all whitespace-pre-wrap text-faint select-text">{{ tool.picture.path }}</p>
      </div>
      <div v-else class="relative overflow-hidden" :style="{ height: `${boxHeight}px` }">
        <div
          v-if="!ready"
          class="absolute inset-0 bg-sunken"
          aria-hidden="true"
          data-test="picture-placeholder"
        />
        <p
          v-if="!ready && loadingText"
          class="absolute inset-0 grid place-items-center text-[13.5px] text-muted"
          data-test="picture-loading"
        >{{ texts.loading }}</p>
        <PictureFrame
          v-if="state.kind === 'present'"
          :id="id"
          :title="title"
          :max="max"
          :enlarged="false"
          :height="frameHeight"
          :class="ready ? '' : 'invisible'"
          data-test="picture-frame"
          @ready="onReady"
          @height="onHeight"
          @navigated="onNavigated"
        />
      </div>
    </div>
    <PictureEnlarged
      v-if="enlarged && state.kind === 'present'"
      :id="id"
      :title="title"
      @close="closeEnlarged"
      @navigated="onNavigated"
    />
  </div>
</template>
