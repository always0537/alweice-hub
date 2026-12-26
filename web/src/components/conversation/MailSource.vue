<script setup lang="ts">
// Where a message of another session came from (PRD-57): one line over it. Its text is plain, as
// the title is whatever that session is called.
import { computed } from 'vue'
import type { Mail } from '../../api'
import { texts } from '../../texts'

const props = defineProps<{ mail: Mail }>()

const source = computed(() => {
  const { title, agent, machine } = props.mail.from
  return texts.mailFrom(title.trim() || texts.untitledConversation, agent, machine)
})
</script>

<template>
  <span class="max-w-full text-[12px] break-words text-faint" data-test="mail-from">{{ source }}</span>
</template>
