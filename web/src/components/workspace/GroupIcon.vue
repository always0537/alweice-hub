<script setup lang="ts">
import { texts } from '../../texts'
import type { DiffGroup } from '../../workspace/tabs'
import Icon from '../ui/Icon.vue'

const { group } = defineProps<{ group: DiffGroup }>()

const icons = { uncommitted: 'pencil', committed: 'commit' } as const
</script>

<template>
  <span class="grid shrink-0" role="img" :aria-label="texts.diffGroup[group]" data-test="group-icon">
    <Icon :name="icons[group]" :size="14" />
  </span>
</template>
