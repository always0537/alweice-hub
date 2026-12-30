<script setup lang="ts">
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
