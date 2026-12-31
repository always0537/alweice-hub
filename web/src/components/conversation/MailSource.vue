<script setup lang="ts">
import type { Mail } from '../../api'
import { sourceOf } from '../../mail'

const props = defineProps<{ mail: Mail }>()
</script>

<template>
  <span class="max-w-full text-[12px] break-words text-faint" data-test="mail-from">{{
    sourceOf(props.mail)
  }}</span>
</template>
