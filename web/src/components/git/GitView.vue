<script setup lang="ts">
import { computed } from 'vue'
import { conversationInGit, gitFolderOf } from '../../gitFolder'
import { texts } from '../../texts'
import GitChanges from './GitChanges.vue'

const at = computed(() => gitFolderOf(conversationInGit.value))
</script>

<template>
  <section class="flex min-h-0 min-w-0 flex-1 flex-col" :aria-label="texts.git" data-test="git-view">
    <GitChanges
      v-if="at.state === 'found'"
      :key="`${at.machine}\u0000${at.folder}`"
      :machine="at.machine"
      :folder="at.folder"
    />
    <p v-else class="p-3 text-[13px] text-muted" role="status" data-test="git-message">
      {{ at.state === 'none' ? at.why : texts.loading }}
    </p>
  </section>
</template>
