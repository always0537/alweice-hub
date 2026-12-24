<script setup lang="ts">
// One picture the user sent (PRD-51), on a tile that has the same size before the picture is
// there, with it and without it, so the conversation never moves. Pressing it shows the whole
// picture filling the window; Escape, Close or a click beside the picture closes that.
//
// An <img> does not tell why it failed, so the core is asked then: gone (404, after 30 days), or
// anything else, which can be tried again.
import { computed, nextTick, ref, useTemplateRef } from 'vue'
import { getSentPicture, machinePath, sentPicturePath } from '../../api'
import { texts } from '../../texts'
import EnlargedDialog from './EnlargedDialog.vue'
import { useMachine } from './machine'

const props = defineProps<{ id: string; title: string }>()
const machine = useMachine()

const state = ref<'loading' | 'shown' | 'gone' | 'failed'>('loading')
const tries = ref(0)
// Another address each time: the browser would not ask again for the one that failed.
const src = computed(
  () =>
    machinePath(machine.value, sentPicturePath(props.id)) +
    (tries.value > 0 ? `?try=${tries.value}` : ''),
)

async function onError() {
  let kept = true
  try {
    kept = (await getSentPicture(props.id, machine.value)) === 'present'
  } catch {
    // Not known: it can be tried again.
  }
  state.value = kept ? 'failed' : 'gone'
}

function retry() {
  tries.value++
  state.value = 'loading'
}

const button = useTemplateRef<HTMLButtonElement>('button')
const enlarged = ref(false)
async function close() {
  if (!enlarged.value) return
  enlarged.value = false
  await nextTick()
  button.value?.focus({ preventScroll: true })
}
</script>

<template>
  <div
    class="size-40 overflow-hidden rounded-xl border border-line bg-sunken part-narrow:size-32"
    :data-state="state"
    data-test="sent-picture"
  >
    <div
      v-if="state === 'gone' || state === 'failed'"
      class="flex size-full flex-col items-center justify-center gap-1.5 p-2 text-center text-[12.5px] text-muted"
    >
      <p>{{ state === 'gone' ? texts.sentPictureGone : texts.sentPictureFailed }}</p>
      <button
        v-if="state === 'failed'"
        type="button"
        class="rounded-md px-2 py-1 font-medium text-fg-2 hover:bg-surface hover:text-fg"
        data-test="sent-picture-retry"
        @click="retry"
      >
        {{ texts.retry }}
      </button>
    </div>
    <button
      v-else
      ref="button"
      type="button"
      class="block size-full cursor-zoom-in focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none focus-visible:ring-inset disabled:cursor-default"
      :disabled="state !== 'shown'"
      @click="enlarged = true"
    >
      <img
        :src="src"
        :alt="title"
        class="size-full object-cover"
        :class="state === 'shown' ? '' : 'invisible'"
        draggable="false"
        @load="state = 'shown'"
        @error="onError"
      />
    </button>
    <EnlargedDialog v-if="enlarged" :title="title" @close="close">
      <div class="grid min-h-full place-items-center p-4" data-test="picture-around" @click.self="close">
        <img :src="src" :alt="title" class="max-h-[calc(100dvh-2rem)] max-w-full" draggable="false" />
      </div>
    </EnlargedDialog>
  </div>
</template>
