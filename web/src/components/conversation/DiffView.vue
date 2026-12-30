<script setup lang="ts">
// Whitespace inside the <pre> shows: only the line break before each row's </span> may be there.
import { computed } from 'vue'
import type { ToolDiff } from '../../api'
import { codePre, diffRows, stripAnsi } from './tools'

const props = defineProps<{ diff: ToolDiff }>()

const rows = computed(() => diffRows(props.diff))

const rowTone = { add: 'bg-add text-add-ink', del: 'bg-del text-del-ink', ctx: 'text-fg-2' }
const sign = { add: '+', del: '−', ctx: ' ' }
</script>

<template>
  <pre :class="[codePre, 'py-2']"><span
      v-for="(r, i) in rows"
      :key="i"
      class="block px-3"
      :class="rowTone[r.kind]"
      :data-row="r.kind"
    ><span class="inline-block w-[1.4em] select-none" :class="r.kind === 'ctx' ? 'text-faint' : ''">{{ sign[r.kind] }}</span>{{ stripAnsi(r.line) }}
</span></pre>
</template>
