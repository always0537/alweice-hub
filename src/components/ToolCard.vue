<script setup lang="ts">
import { computed, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { diffLines } from 'diff';
import { toolTarget, toolVerb } from '../tools';
import CopyBtn from './CopyBtn.vue';
import Icon from './Icon.vue';

const props = defineProps<{
  tool: { name: string; toolKind?: string; title?: string; input: Record<string, unknown>; result?: { text: string; isError?: boolean }; running?: boolean };
}>();
const { t } = useI18n();

const str = (v: unknown) => (typeof v === 'string' ? v : '');
// e.g. git diff --color
const stripAnsi = (s: string) => s.replace(/\x1b\[[0-9;?]*[A-Za-z]/g, '');

const verb = computed(() => toolVerb(props.tool));
const target = computed(() => toolTarget(props.tool));
const hasDiff = computed(() => props.tool.name === 'Edit');
const output = computed(() => (props.tool.result ? stripAnsi(props.tool.result.text) : ''));
const hasBody = computed(
  () => hasDiff.value || (props.tool.name !== 'Read' && output.value.length > 0) || (!target.value && !props.tool.result),
);
const state = computed(() => (props.tool.running ? 'running' : props.tool.result?.isError ? 'failed' : 'done'));
const open = ref(hasDiff.value || state.value === 'failed');

const diffRows = computed(() => {
  if (!hasDiff.value) return [];
  return diffLines(str(props.tool.input.old_string), str(props.tool.input.new_string)).flatMap((p) =>
    p.value
      .replace(/\n$/, '')
      .split('\n')
      .map((line) => ({ line, kind: p.added ? 'add' : p.removed ? 'del' : 'ctx' }) as const),
  );
});
const diffStat = computed(() => ({
  added: diffRows.value.filter((r) => r.kind === 'add').length,
  removed: diffRows.value.filter((r) => r.kind === 'del').length,
}));
const copyPayload = computed(() =>
  hasDiff.value ? str(props.tool.input.new_string) : output.value || JSON.stringify(props.tool.input, null, 2),
);

const border = { running: 'border-[color-mix(in_srgb,var(--working)_40%,var(--line))]', failed: 'border-error-border', done: 'border-line' };
const rowTone = { add: 'bg-add text-add-ink', del: 'bg-del text-del-ink', ctx: 'text-fg-2' };
const pre = 'scroll-thin m-0 max-h-80 overflow-auto font-mono text-[12.5px] leading-[1.55] whitespace-pre';
</script>

<template>
  <div class="overflow-hidden rounded-lg border bg-surface text-[13px]" :class="border[state]">
    <button
      type="button"
      class="flex w-full items-center gap-2.5 px-3 py-2 text-left text-fg enabled:hover:bg-surface-hover"
      :disabled="!hasBody"
      :aria-expanded="hasBody ? open : undefined"
      @click="open = !open"
    >
      <span class="shrink-0 font-medium text-muted">{{ verb }}</span>
      <span v-if="target" class="min-w-0 truncate font-mono text-[12.5px]">{{ target }}</span>
      <span
        v-if="hasDiff"
        class="inline-flex shrink-0 items-center gap-1.5 font-mono text-xs font-medium"
        :aria-label="t('tool.diffStat', diffStat)"
      >
        <span v-if="diffStat.added" class="text-add-ink">+{{ diffStat.added }}</span>
        <span v-if="diffStat.removed" class="text-del-ink">−{{ diffStat.removed }}</span>
      </span>
      <span
        class="ml-auto inline-flex shrink-0 items-center gap-1.5 text-xs"
        :class="state === 'running' ? 'font-medium text-working' : state === 'failed' ? 'font-medium text-error' : 'text-faint'"
      >
        <span v-if="state === 'running'" class="mark mark-working" aria-hidden="true" />
        {{ state === 'running' ? t('tool.running') : state === 'failed' ? t('tool.failed') : '' }}
      </span>
      <Icon
        v-if="hasBody"
        name="chevron"
        class="text-faint transition-transform duration-150 motion-reduce:transition-none"
        :class="open ? 'rotate-90' : ''"
      />
    </button>

    <div v-if="open && hasBody" class="border-t border-line bg-code">
      <div class="flex items-center justify-between border-b border-line bg-code-head py-1 pr-2.5 pl-3">
        <span class="text-[11.5px] text-muted">{{ hasDiff ? t('tool.changes') : t('tool.output') }}</span>
        <CopyBtn :text="copyPayload" :label="hasDiff ? t('tool.copyNewCode') : t('tool.copyOutput')" />
      </div>
      <pre v-if="hasDiff" :class="[pre, 'py-1.5']"><span
          v-for="(r, i) in diffRows"
          :key="i"
          class="block px-3"
          :class="rowTone[r.kind]"
        ><span class="inline-block w-[1.4em] select-none" :class="r.kind === 'ctx' ? 'text-faint' : ''">{{ r.kind === 'add' ? '+' : r.kind === 'del' ? '−' : ' ' }}</span>{{ r.line }}
</span></pre>
      <pre v-else :class="[pre, 'px-3 py-2.5 text-fg-2']">{{ output || JSON.stringify(tool.input, null, 2) }}</pre>
    </div>
  </div>
</template>
