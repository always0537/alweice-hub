<script setup lang="ts">
import { computed, ref } from 'vue'
import {
  actionOf,
  type Choosing,
  isReadable,
  type Note,
  obstaclesOf,
  type Pull,
} from '../../pulls'
import { texts } from '../../texts'
import { ago } from '../../time'
import { iconButton } from '../files/iconButton'
import Icon from '../ui/Icon.vue'
import MergeOptions from './MergeOptions.vue'
import PersonMark from './PersonMark.vue'
import PullDetails from './PullDetails.vue'
import { tones } from './tones'

const { pull, now, room, isOpen, choosing, isBusy, note } = defineProps<{
  pull: Pull
  now: number
  room: number
  isOpen: boolean
  choosing: Choosing | null
  isBusy: boolean
  note: Note | null
}>()
const emit = defineEmits<{ toggle: []; choose: []; cancel: []; merge: []; approve: [] }>()

const obstacle = computed(() => obstaclesOf(pull)[0] ?? null)

const fitting = computed(() => (pull.people.length > room ? room - 1 : pull.people.length))
const first = computed(() => pull.people.slice(0, fitting.value))
const rest = computed(() => pull.people.slice(fitting.value))
const isRestShown = ref(false)

const builds = {
  running: { icon: 'clock', color: 'text-waiting' },
  failed: { icon: 'failed', color: 'text-error' },
} as const
const build = computed(() => {
  if (pull.build === null || pull.build === 'passed') return null
  return { ...builds[pull.build], text: texts.pullBuild[pull.build] }
})
const isBuildShown = ref(false)

const actions = {
  merge: { icon: 'merge', name: texts.mergePull, look: 'bg-accent border-accent text-accent-ink' },
  approve: { icon: 'check', name: texts.approvePull, look: 'border-line-strong text-fg' },
  cancel: { icon: 'close', name: texts.cancel, look: 'border-line-strong text-fg' },
} as const
const action = computed(() => {
  const what = choosing ? 'cancel' : actionOf(pull)
  return what === null ? null : { what, ...actions[what] }
})
const isWaiting = computed(() => isBusy && !choosing)
const isBlocked = computed(() => isBusy || (!choosing && !isReadable(pull)))

function act() {
  if (isBlocked.value) return
  if (action.value?.what === 'merge') emit('choose')
  if (action.value?.what === 'cancel') emit('cancel')
  if (action.value?.what === 'approve') emit('approve')
}

function onEscape(e: Event) {
  if (!choosing) return
  e.preventDefault()
  e.stopPropagation()
  emit('cancel')
}
</script>

<template>
  <li
    class="border-b border-line"
    :data-pull="pull.key"
    data-test="pull"
    @keydown.esc="onEscape"
  >
    <div
      class="flex min-w-0 cursor-pointer items-center gap-2 px-3 py-2 hover:bg-sunken"
      data-test="pull-head"
      @click="emit('toggle')"
    >
      <div class="min-w-0 flex-1">
        <button
          type="button"
          class="block w-full truncate rounded text-left text-[13px] text-fg focus-visible:outline-offset-0"
          :data-tip="pull.title"
          :aria-expanded="isOpen"
          data-test="pull-title"
        >
          {{ pull.title }}
        </button>
        <p class="flex min-w-0 text-xs text-muted" data-test="pull-where">
          <span class="truncate">{{ pull.repo }}</span>
          <span class="shrink-0 whitespace-pre">{{
            texts.pullNumberAndTime(pull.number, ago(pull.updatedAt, now))
          }}</span>
        </p>
        <div
          v-if="obstacle || pull.people.length > 0"
          class="mt-1.5 flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1"
        >
          <div v-if="first.length > 0" class="flex shrink-0 items-center gap-1.5">
            <PersonMark v-for="(person, i) in first" :key="i" :person="person" />
            <button
              v-if="rest.length > 0"
              type="button"
              class="h-5 min-w-5 rounded-full px-1 text-[11px] text-muted hover:bg-line hover:text-fg"
              :aria-label="texts.moreReviewers(rest.length)"
              :data-tip="texts.moreReviewers(rest.length)"
              :aria-expanded="isRestShown"
              data-test="pull-more-people"
              @click.stop="isRestShown = !isRestShown"
            >
              +{{ rest.length }}
            </button>
          </div>
          <div v-if="isRestShown && rest.length > 0" class="flex w-full flex-wrap gap-1.5">
            <PersonMark v-for="(person, i) in rest" :key="i" :person="person" />
          </div>
          <span
            v-if="obstacle"
            class="max-w-full min-w-0 truncate text-xs"
            :class="tones[obstacle.tone]"
            :data-tip="obstacle.text"
            data-test="pull-reason"
            >{{ obstacle.text }}</span
          >
        </div>
      </div>
      <button
        v-if="build"
        type="button"
        :class="iconButton()"
        :aria-label="build.text"
        :data-tip="build.text"
        :aria-expanded="isBuildShown"
        data-test="pull-build"
        @click.stop="isBuildShown = !isBuildShown"
      >
        <Icon :name="build.icon" :class="build.color" />
      </button>
      <button
        v-if="action"
        type="button"
        class="inline-grid size-[34px] shrink-0 place-items-center rounded-lg border aria-disabled:opacity-45"
        :class="action.look"
        :aria-label="action.name"
        :data-tip="action.name"
        :aria-disabled="isBlocked || undefined"
        :aria-busy="isWaiting || undefined"
        data-test="pull-action"
        @click.stop="act"
      >
        <span
          v-if="isWaiting"
          class="mark mark-working border-current border-r-transparent"
          aria-hidden="true"
        />
        <Icon v-else :name="action.icon" />
      </button>
    </div>
    <p
      v-if="build && isBuildShown"
      class="truncate px-3 pb-2 text-xs"
      :class="build.color"
      role="status"
      data-test="pull-build-text"
    >
      {{ build.text }}
    </p>
    <p
      v-if="note"
      class="px-3 pb-2 text-xs break-words"
      :class="note.isFailure ? 'text-error' : 'text-muted'"
      :role="note.isFailure ? 'alert' : 'status'"
      data-test="pull-note"
    >
      {{ note.text }}
    </p>
    <MergeOptions
      v-if="choosing"
      :pull="pull"
      :choosing="choosing"
      :is-busy="isBusy"
      @merge="emit('merge')"
    />
    <PullDetails v-if="isOpen" :pull="pull" />
  </li>
</template>
