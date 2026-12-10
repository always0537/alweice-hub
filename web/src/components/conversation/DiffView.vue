<script setup lang="ts">
// A file edit's diff as rows: each line added, removed or kept, with its sign in front. Shared by
// the tool card and the changed files card. The lines are shown as text, never as HTML.
//
// Whitespace inside the <pre> shows: the line break before each row's </span> is on purpose (each
// row's text ends with it), and nothing else may go between the tags.
import { computed } from 'vue'
import type { ToolDiff } from '../../api'
import { codePre, diffRows, stripAnsi } from './tools'

const props = defineProps<{ diff: ToolDiff }>()

// The cached rows: shared, so only read.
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
