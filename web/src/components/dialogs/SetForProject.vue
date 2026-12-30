<script setup lang="ts">
// Under a row of Plugins or Services that is about one project: the kinds of agent something is set
// for there, and Use default, which takes that back for all of them.
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'

defineProps<{
  of: 'plugin' | 'service'
  /** The names of the kinds. */
  kinds: string[]
}>()
const emit = defineEmits<{ useDefault: [] }>()
</script>

<template>
  <div class="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 text-xs text-muted">
    <p class="min-w-0 break-words" :data-test="`${of}-set`">
      {{ texts.setForThisProject(kinds) }}
    </p>
    <Btn
      class="ml-auto"
      size="sm"
      variant="quiet"
      :data-test="`${of}-use-default`"
      @click="emit('useDefault')"
    >
      {{ texts.projectPluginUseDefault }}
    </Btn>
  </div>
</template>
