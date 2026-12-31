<script setup lang="ts">
import { computed } from 'vue'
import type { Mail } from '../../api'
import { mailLines } from './mail'

const props = defineProps<{ mail: Mail; searched?: boolean }>()

const lines = computed(() => mailLines(props.mail))
const find = computed(() => (props.searched ? '' : undefined))
const small = 'max-w-full text-[12px] break-words'
</script>

<template>
  <span :class="[small, 'text-faint']" data-test="mail-from">{{ lines.source }}<template v-if="lines.status !== null"> · <span class="text-fg-2" data-test="mail-status" :data-find="find">{{ lines.status }}</span></template></span>
  <span
    v-for="(said, i) in lines.said"
    :key="i"
    :class="[small, 'text-muted']"
    data-test="mail-said"
    :data-find="find"
  >{{ said }}</span>
</template>
