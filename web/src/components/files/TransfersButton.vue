<script setup lang="ts">
import { computed } from 'vue'
import { unfinishedCount } from '../../files/transfers'
import { openTransfers, transfersView } from '../../files/transfersView'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'
import { iconButton } from './iconButton'

const count = unfinishedCount()
const label = computed(() => texts.transfersButton(count.value))
</script>

<template>
  <button
    type="button"
    class="relative"
    :class="iconButton(transfersView.open ? 'open' : 'plain')"
    :aria-label="label"
    :data-tip="label"
    :aria-pressed="transfersView.open"
    data-test="transfers-button"
    @click="openTransfers"
  >
    <Icon name="transfer" />
    <span
      v-if="count > 0"
      aria-hidden="true"
      class="absolute -top-1 -right-1 rounded-full bg-accent px-1 text-[10.5px] leading-[15px] font-semibold text-accent-ink tabular-nums"
      data-test="transfers-count"
      >{{ texts.transfersBadge(count) }}</span
    >
  </button>
</template>
