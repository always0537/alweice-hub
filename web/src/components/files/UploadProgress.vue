<script setup lang="ts">
// The upload under way, at the bottom of the files panel (uploads.ts): which file of how many,
// its name, the bytes sent of the batch, and Cancel. Shown whatever machine or folder the panel
// shows meanwhile: the upload goes where it was started for. Holds the inputs the upload
// buttons open too.
import { cancelUpload, uploadState } from '../../files/uploads'
import { texts } from '../../texts'
import UploadInputs from './UploadInputs.vue'

const btn =
  'h-6 shrink-0 rounded-md border border-line px-2 text-[11.5px] font-medium text-fg hover:bg-sunken'
</script>

<template>
  <UploadInputs />
  <div
    v-if="uploadState.progress"
    class="flex items-center gap-1.5 border-t border-line px-3 py-2 text-[12.5px]"
    data-test="upload-progress"
  >
    <span class="min-w-0 flex-1 truncate" data-test="upload-progress-text">{{
      texts.uploadingProgress(
        uploadState.progress.index,
        uploadState.progress.count,
        uploadState.progress.name,
        texts.fileSize(uploadState.progress.done),
        texts.fileSize(uploadState.progress.total),
      )
    }}</span>
    <button type="button" :class="btn" data-test="upload-cancel" @click="cancelUpload">
      {{ texts.cancel }}
    </button>
  </div>
</template>
