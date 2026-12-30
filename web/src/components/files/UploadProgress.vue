<script setup lang="ts">
import { cancelUpload, uploadState } from '../../files/uploads'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'
import { iconButton } from './iconButton'
import UploadInputs from './UploadInputs.vue'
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
    <button
      type="button"
      class="-my-0.5"
      :class="iconButton()"
      :aria-label="texts.cancel"
      :data-tip="texts.cancel"
      data-test="upload-cancel"
      @click="cancelUpload"
    >
      <Icon name="close" />
    </button>
  </div>
</template>
