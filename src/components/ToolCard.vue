<script setup lang="ts">
import { computed, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { diffLines } from 'diff';
import { toolIcon, toolTarget, toolVerb } from '../tools';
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
const icon = computed(() => toolIcon(props.tool));
const hasDiff = computed(() => props.tool.name === 'Edit');
const output = computed(() => (props.tool.result ? stripAnsi(props.tool.result.text) : ''));
const hasBody = computed(
  () => hasDiff.value || (props.tool.name !== 'Read' && output.value.length > 0) || (!target.value && !props.tool.result),
);
const state = computed(() => (props.tool.running ? 'running' : props.tool.result?.isError ? 'failed' : 'done'));
const open = ref(state.value === 'failed');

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

const rowTone = { add: 'bg-add text-add-ink', del: 'bg-del text-del-ink', ctx: 'text-fg-2' };
const pre = 'scroll-thin m-0 max-h-64 overflow-auto font-mono text-[12.5px] leading-[1.55] whitespace-pre';
</script>

<template>
  <div>
    <button
      type="button"
      class="group/tool flex min-h-[26px] w-full items-center gap-2 rounded-md text-left text-[14px] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent focus-visible:ring-inset"
      :class="hasBody ? 'cursor-pointer' : 'cursor-default'"
      :aria-expanded="hasBody ? open : undefined"
      @click="hasBody && (open = !open)"
    >
      <Icon :name="icon" :size="15" :class="state === 'failed' ? 'text-error' : 'text-faint'" />
      <span class="shrink-0 text-faint transition-colors duration-100 group-hover/tool:text-fg">{{ verb }}</span>
      <span v-if="target" class="min-w-0 truncate font-mono text-[13px] text-fg-2" :data-tip="target">{{ target }}</span>
      <span class="ml-auto flex shrink-0 items-center gap-1.5 pl-2 font-mono text-xs">
        <template v-if="hasDiff">
          <span v-if="diffStat.added" class="text-add-ink" :aria-label="t('tool.diffStat', diffStat)">+{{ diffStat.added }}</span>
          <span v-if="diffStat.removed" class="text-del-ink">−{{ diffStat.removed }}</span>
        </template>
        <span v-if="state === 'running'" class="mark mark-working" :aria-label="t('tool.running')" />
        <span v-else-if="state === 'failed'" class="font-sans font-medium text-error">{{ t('tool.failed') }}</span>
        <Icon
          v-if="hasBody"
          name="chevron"
          :size="13"
          class="text-faint transition-transform duration-150 motion-reduce:transition-none"
          :class="open ? 'rotate-90' : ''"
        />
      </span>
    </button>

    <div v-if="open && hasBody" class="relative mt-1 mb-1.5 ml-6 overflow-hidden rounded-lg border border-line bg-code">
      <div class="absolute top-1 right-1 z-[1]">
        <CopyBtn :text="copyPayload" :label="hasDiff ? t('tool.copyNewCode') : t('tool.copyOutput')" />
      </div>
      <pre v-if="hasDiff" :class="[pre, 'py-2']"><span
          v-for="(r, i) in diffRows"
          :key="i"
          class="block px-3"
          :class="rowTone[r.kind]"
        ><span class="inline-block w-[1.4em] select-none" :class="r.kind === 'ctx' ? 'text-faint' : ''">{{ r.kind === 'add' ? '+' : r.kind === 'del' ? '−' : ' ' }}</span>{{ r.line }}
</span></pre>
      <pre v-else :class="[pre, 'px-3 py-2 text-fg-2']">{{ output || JSON.stringify(tool.input, null, 2) }}</pre>
    </div>
  </div>
</template>
