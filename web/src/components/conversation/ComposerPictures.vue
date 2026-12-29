<script setup lang="ts">
// The pictures (PRD-51) and files (PRD-70) added to the message being written, over the field: each
// picture on a tile, with a mark while it is uploaded, each file by its name, and all with a button
// that takes it off. Why one could not be added is below
// them, with Retry when that can help. Taken off with the keyboard or not, the focus stays here:
// on the next such button, or, once none is left, wherever `emptied` puts it.
import { nextTick, useTemplateRef } from 'vue'
import type { PendingPicture } from '../../pendingPictures'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'
import MessageFile from './MessageFile.vue'

const props = defineProps<{
  pictures: readonly PendingPicture[]
  /** The full paths of the files. */
  files: readonly string[]
}>()
const emit = defineEmits<{
  remove: [picture: PendingPicture]
  removeFile: [path: string]
  retry: [picture: PendingPicture]
  emptied: []
}>()

const tiles = useTemplateRef<HTMLElement>('tiles')

function remove(p: PendingPicture) {
  const at = props.pictures.indexOf(p)
  emit('remove', p)
  void focusNext(at)
}

function removeFile(path: string) {
  const at = props.pictures.length + props.files.indexOf(path)
  emit('removeFile', path)
  void focusNext(at)
}

/** `at`: which of the buttons was pressed. */
async function focusNext(at: number) {
  await nextTick()
  const left = tiles.value?.querySelectorAll<HTMLElement>('[data-remove]') ?? []
  const next = left[Math.min(at, left.length - 1)]
  if (next) next.focus()
  else emit('emptied')
}
</script>

<template>
  <div v-if="pictures.length + files.length > 0" class="px-3 pt-3" data-test="composer-pictures">
    <ul ref="tiles" class="flex flex-wrap items-end gap-2">
      <li
        v-for="(p, i) in pictures"
        :key="p.key"
        class="relative grid size-[72px] place-items-center overflow-hidden rounded-lg border bg-sunken"
        :class="p.state === 'failed' ? 'border-error' : 'border-line'"
        :aria-busy="p.state === 'adding'"
        :data-state="p.state"
        data-test="composer-picture"
      >
        <img
          v-if="p.preview"
          :src="p.preview"
          :alt="texts.pictureNumber(i + 1)"
          class="absolute inset-0 size-full object-cover"
          :class="p.state === 'ready' ? '' : 'opacity-40'"
          draggable="false"
        />
        <span v-else class="sr-only">{{ texts.pictureNumber(i + 1) }}</span>
        <span
          v-if="p.state !== 'ready'"
          class="mark relative"
          :class="p.state === 'adding' ? 'mark-working' : 'mark-failed'"
          aria-hidden="true"
        />
        <button
          type="button"
          class="absolute top-0.5 right-0.5 inline-grid size-7 place-items-center rounded-full border border-line bg-surface text-muted hover:text-fg focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none"
          :aria-label="texts.removePicture"
          :data-tip="texts.removePicture"
          data-remove
          data-test="remove-picture"
          @click="remove(p)"
        >
          <Icon name="close" :size="13" />
        </button>
      </li>
      <li v-for="path in files" :key="path" class="flex max-w-full min-w-0" data-test="composer-file">
        <MessageFile :path="path">
          <button
            type="button"
            class="inline-grid size-7 shrink-0 place-items-center rounded-full text-muted hover:text-fg focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none"
            :aria-label="texts.removeFile"
            :data-tip="texts.removeFile"
            data-remove
            data-test="remove-file"
            @click="removeFile(path)"
          >
            <Icon name="close" :size="13" />
          </button>
        </MessageFile>
      </li>
    </ul>
    <template v-for="p in pictures" :key="p.key">
      <p
        v-if="p.state === 'failed'"
        class="mt-1.5 text-[13px] break-words text-error"
        role="alert"
        data-test="picture-error"
      >
        {{ p.error }}
        <button
          v-if="p.retryable"
          type="button"
          class="rounded-md px-1.5 py-0.5 font-medium text-fg-2 hover:bg-sunken hover:text-fg"
          data-test="retry-picture"
          @click="emit('retry', p)"
        >
          {{ texts.retry }}
        </button>
      </p>
    </template>
  </div>
</template>
