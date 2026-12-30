<script setup lang="ts">
// The files panel's Transfers button (PRD-39 decision 3): there whatever the panel shows, with how
// many transfers are not over yet on its icon. Not a top action (`registerTopAction`): those cannot
// be pressed before the root is read, and this one always can, on a machine offline too.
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
