<script setup lang="ts">
// A file that cannot be shown (PRD-37 acceptance 20): its name, its size and a download. The
// size is the tab's (files/fileTabs.ts), which follows the file's changes, so a new `version`
// needs nothing here.
import { computed } from 'vue'
import { downloadUrl } from '../../files/api'
import { fileTabEntry } from '../../files/fileTabs'
import { baseName } from '../../files/path'
import type { ViewerProps } from '../../files/viewers'
import { texts } from '../../texts'

const props = defineProps<ViewerProps>()
const entry = fileTabEntry(props.machine, props.path)
const name = computed(() => baseName(props.machine, props.path))
</script>

<template>
  <div
    class="flex min-h-0 flex-1 flex-col items-center justify-center gap-2 overflow-y-auto p-6 text-center text-[13.5px]"
    data-test="other-viewer"
  >
    <p class="text-muted">{{ texts.noPreview }}</p>
    <p class="font-medium break-all text-fg" data-test="file-name">{{ name }}</p>
    <p class="text-muted" data-test="file-size">{{ texts.fileSize(entry.size) }}</p>
    <a
      class="mt-2 inline-flex h-8 items-center rounded-lg border border-line bg-surface px-3 font-medium text-fg hover:border-line-strong hover:bg-surface-hover"
      :href="downloadUrl(machine, path)"
      download
      data-test="file-download"
    >
      {{ texts.download }}
    </a>
  </div>
</template>
