<script setup lang="ts">
// The file inputs the upload buttons and menu items open (uploadPick.ts); never shown, as the
// browser's own chooser is what the user sees.
import { onBeforeUnmount, onMounted, useTemplateRef } from 'vue'
import { picked, setUploadInputs } from '../../files/uploadPick'

const filesEl = useTemplateRef<HTMLInputElement>('files')
const folderEl = useTemplateRef<HTMLInputElement>('folder')

onMounted(() => {
  // Set here: Vue's types for an input do not know the attribute.
  if (folderEl.value) folderEl.value.webkitdirectory = true
  setUploadInputs(filesEl.value, folderEl.value)
})
onBeforeUnmount(() => setUploadInputs(null, null))
</script>

<template>
  <input
    ref="files"
    type="file"
    multiple
    class="hidden"
    tabindex="-1"
    aria-hidden="true"
    data-test="upload-input"
    @change="picked($event.target as HTMLInputElement)"
  />
  <input
    ref="folder"
    type="file"
    class="hidden"
    tabindex="-1"
    aria-hidden="true"
    data-test="upload-folder-input"
    @change="picked($event.target as HTMLInputElement)"
  />
</template>
