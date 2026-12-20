<script setup lang="ts">
// A text file, whole, as the tab read it. Replaced by the real text viewer next.
import { ref, watch } from 'vue'
import { readChunk } from '../../files/api'
import { fileTabEntry, type ChunkResult } from '../../files/fileTabs'
import type { ViewerProps } from '../../files/viewers'

const props = defineProps<ViewerProps>()
const entry = fileTabEntry(props.machine, props.path)

function decode(chunk: ChunkResult): string {
  let decoder: TextDecoder
  try {
    decoder = new TextDecoder(entry.encoding ?? chunk.encoding ?? 'utf-8')
  } catch {
    decoder = new TextDecoder('utf-8')
  }
  return decoder.decode(chunk.bytes)
}

const content = ref<string>(typeof entry.text === 'string' ? entry.text : '')
if (entry.first) {
  content.value = decode(entry.first)
  entry.text = content.value
  entry.first = null
}

watch(
  () => props.version,
  async () => {
    try {
      const chunk = await readChunk(props.machine, props.path, 0)
      content.value = decode(chunk)
      entry.text = content.value
    } catch {
      // Kept as it was.
    }
  },
)
</script>

<template>
  <div class="flex min-h-0 flex-1 flex-col" data-test="text-viewer">
    <div class="min-h-0 flex-1 overflow-auto" data-test="text-scroll">
      <pre data-test="text-code">{{ content }}</pre>
    </div>
  </div>
</template>
