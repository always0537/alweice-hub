<script setup lang="ts">
// The files panel's Transfers button (PRD-39 decision 3): there whatever the panel shows, with how
// many transfers are not over yet. Not a top action (`registerTopAction`): those cannot be pressed
// before the root is read, and this one always can, on a machine offline too.
import { unfinishedCount } from '../../files/transfers'
import { openTransfers, transfersView } from '../../files/transfersView'
import { texts } from '../../texts'

const count = unfinishedCount()
</script>

<template>
  <button
    type="button"
    class="inline-flex h-7 shrink-0 items-center rounded-md px-2 text-[13px] text-muted tabular-nums transition-colors duration-100 hover:bg-sunken hover:text-fg"
    :class="transfersView.open ? 'bg-sunken text-fg' : ''"
    :aria-pressed="transfersView.open"
    data-test="transfers-button"
    @click="openTransfers"
  >
    {{ texts.transfersButton(count) }}
  </button>
</template>
