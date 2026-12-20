<script setup lang="ts">
// The result of a change to files, at the very bottom of the files panel (notice.ts). A live
// region: a screen reader says it, and focus stays where it is (on the tree, most often).
import { ref, watch } from 'vue'
import { hideNotice, noticeState, undoNotice } from '../../files/notice'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'

const open = ref(false)
watch(
  () => noticeState.notice,
  () => (open.value = false),
)

const btn =
  'h-6 shrink-0 rounded-md border border-line px-2 text-[11.5px] font-medium text-fg hover:bg-sunken'
</script>

<template>
  <div
    v-if="noticeState.notice"
    :role="noticeState.notice.failed ? 'alert' : 'status'"
    class="border-t border-line px-3 py-2 text-[12.5px]"
    data-test="file-notice"
  >
    <div class="flex items-center gap-1.5">
      <span class="min-w-0 flex-1" data-test="file-notice-text">{{ noticeState.notice.text }}</span>
      <button
        v-if="noticeState.notice.undo"
        type="button"
        :class="btn"
        data-test="file-notice-undo"
        @click="undoNotice"
      >
        {{ texts.undo }}
      </button>
      <button
        v-if="noticeState.notice.details.length > 0"
        type="button"
        :class="btn"
        :aria-expanded="open"
        data-test="file-notice-details"
        @click="open = !open"
      >
        {{ texts.details }}
      </button>
      <button
        type="button"
        class="inline-grid size-6 shrink-0 place-items-center rounded-md text-muted hover:bg-sunken hover:text-fg"
        :aria-label="texts.close"
        data-test="file-notice-close"
        @click="hideNotice"
      >
        <Icon name="close" />
      </button>
    </div>
    <ul
      v-if="open"
      class="scroll-thin mt-1.5 max-h-32 overflow-y-auto text-muted"
      data-test="file-notice-list"
    >
      <li v-for="(d, i) in noticeState.notice.details" :key="i" class="truncate">
        {{ d.name }} — {{ d.reason }}
      </li>
    </ul>
  </div>
</template>
