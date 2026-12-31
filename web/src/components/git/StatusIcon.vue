<script setup lang="ts">
import type { ChangeStatus } from '../../git'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'

const { status } = defineProps<{ status: ChangeStatus }>()

const looks = {
  modified: { icon: 'fileModified', color: 'text-waiting' },
  added: { icon: 'fileAdded', color: 'text-add-ink' },
  deleted: { icon: 'fileDeleted', color: 'text-del-ink' },
  renamed: { icon: 'fileRenamed', color: 'text-waiting' },
} as const
</script>

<template>
  <span
    class="grid shrink-0"
    :class="looks[status].color"
    role="img"
    :aria-label="texts.diffStatus[status]"
    :data-tip="texts.diffStatus[status]"
    data-test="git-status"
  >
    <Icon :name="looks[status].icon" :size="14" />
  </span>
</template>
