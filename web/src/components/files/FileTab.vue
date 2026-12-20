<script setup lang="ts">
// What a file's tab shows. For now only its name: PRD37-S7 makes it the file's view.
import { computed } from 'vue'
import type { MachineId } from '../../api'
import { baseName } from '../../files/path'

const props = defineProps<{ machine: MachineId; path: string; line?: number }>()
const name = computed(() => baseName(props.machine, props.path))
</script>

<template>
  <section class="min-h-0 flex-1 overflow-y-auto p-6 text-[13.5px] text-fg" data-test="file-tab">
    <p>{{ name }}</p>
  </section>
</template>
