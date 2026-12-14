<script setup lang="ts">
// A picture an agent showed (PRD-24), where its tool was called: a card with the picture's title,
// Enlarge and Open in new tab, and the picture in a sandboxed iframe (PictureFrame) as high as its
// page (80px up to 80% of the scrolling area; past that it scrolls inside). Only a call that
// succeeded with a picture id comes here; a running, failed or id-less one is a ToolCard.
//
// What it shows:
// - while the copy is checked (`GET /api/pictures/{id}`, I3) and while the picture is drawn: a
//   blank placeholder of a fixed height, no text. The iframe is mounted under it, hidden, and
//   shown once its page is ready (I5);
// - the copy gone (404): `Picture expired` and the file's path, nothing to enlarge or open;
// - another error: a failed tool line with the core's message (ToolCard), nothing to enlarge;
// - the core not reached: the placeholder stays; the copy is checked again when the events
//   connect again (or the page loads again);
// - the picture navigated away (no `ready` answering the ping within 300ms of its load, or a
//   second load): one line, `Picture unavailable`; the iframe is taken off (PRD-24 decision 22).
//
// Each height the card takes (the placeholder giving way to the picture, a picture growing, the
// line that replaces it) keeps the reader's place: a reader at the bottom stays at the bottom; a
// card above what the reader sees moves the scroll position by as much as it grew; any other card
// changes nothing. Browsers do not do this for us (no `overflow-anchor` here; WebKit has none).
import { computed, inject, nextTick, onMounted, ref, useTemplateRef, watch } from 'vue'
import { ApiError, getPicture, machinePath, type ToolItem } from '../../api'
import { eventsState } from '../../events'
import { texts } from '../../texts'
import PictureEnlarged from './PictureEnlarged.vue'
import PictureFrame from './PictureFrame.vue'
import ToolCard from './ToolCard.vue'
import { MAX_HEIGHT_PART, PLACEHOLDER_PX } from './picture'
import { useMachine } from './machine'
import { pictureScrollKey } from './scroll'

const props = defineProps<{
  /** A picture card that succeeded with an id. */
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
// Whether the copy could not be checked because the core was not reached.
let unreached = false

const scroll = inject(pictureScrollKey, null)
const card = useTemplateRef<HTMLElement>('card')
const enlargeBtn = useTemplateRef<HTMLButtonElement>('enlargeBtn')

/** The highest height of the card's frame: 80% of the scrolling area. */
function max(): number {
  const area = scroll?.scroller.value?.clientHeight || window.innerHeight
  return Math.floor(area * MAX_HEIGHT_PART)
}

// The frame's page is ready, and the height it reported last (the placeholder's until then).
const ready = ref(false)
const frameHeight = ref(PLACEHOLDER_PX)
const enlarged = ref(false)

/**
 * Changes what the card shows (`change`), keeping the reader's place: measured before, applied,
 * then a reader at the bottom is taken back there, and a card above what is seen moves the scroll
 * position so that what follows it does not move.
 */
async function relayout(change: () => void) {
  const el = card.value
  const area = scroll?.scroller.value ?? null
  const before = el?.getBoundingClientRect()
  const above = !!(before && area && before.bottom <= area.getBoundingClientRect().top)
  change()
  await nextTick()
  if (!scroll || !area || !el || !before) return
  if (!scroll.scrolledUp.value) scroll.toBottom()
  // What follows the card stays where it was on screen. Chromium may already have kept it there
  // (scroll anchoring); WebKit does not: moving by how far the card's bottom moved does both.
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
      // Not reached: the app shows that elsewhere; the placeholder stays.
      unreached = true
      return
    }
  }
  if (state.value.kind !== 'checking') return
  void relayout(() => (state.value = next))
}

onMounted(check)
// Checked again once the events connect again after the core was not reached.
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

/** The card's tool line for a check that failed: the core's message as the reason. */
const failedTool = computed<ToolItem>(() => ({
  ...props.tool,
  ok: false,
  output: state.value.kind === 'failed' ? state.value.message : null,
}))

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
          <a
            :href="machinePath(machine, `/api/pictures/${encodeURIComponent(id)}/view`)"
            target="_blank"
            rel="noopener noreferrer"
            :class="action"
            data-test="picture-open"
          >{{ texts.pictureOpenInNewTab }}</a>
        </template>
      </div>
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
