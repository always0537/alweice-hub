<script setup lang="ts">
// While a paste from another machine is being planned (its files walked, which can take a while),
// at the bottom of the files panel.
import { transferPlanning } from '../../files/transfers'
import { texts } from '../../texts'
</script>

<template>
  <p
    v-if="transferPlanning"
    role="status"
    class="border-t border-line px-3 py-2 text-[12.5px] text-muted"
    data-test="transfer-planning"
  >
    {{ texts.loading }}
  </p>
</template>
