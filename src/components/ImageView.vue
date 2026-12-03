<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, useTemplateRef } from 'vue';
import { useI18n } from 'vue-i18n';
import { formatSize } from '../files';
import Icon from './Icon.vue';

const props = defineProps<{ src: string; name: string; size: number }>();
const { t } = useI18n();

const STEPS = [0.1, 0.25, 0.5, 0.75, 1, 1.5, 2, 3, 4, 6, 8];

const frame = useTemplateRef<HTMLDivElement>('frame');
const natural = ref<{ w: number; h: number }>();
const box = ref({ w: 0, h: 0 });
const failed = ref(false);
/** null fits the image to the view */
const zoom = ref<number | null>(null);

const observer = new ResizeObserver(([e]) => (box.value = { w: e.contentRect.width, h: e.contentRect.height }));
onMounted(() => frame.value && observer.observe(frame.value));
onBeforeUnmount(() => observer.disconnect());

const PAD = 32;
const fitScale = computed(() => {
  if (!natural.value || !box.value.w) return 1;
  const s = Math.min((box.value.w - PAD) / natural.value.w, (box.value.h - PAD) / natural.value.h);
  return Math.max(0.01, Math.min(1, s));
});
const scale = computed(() => zoom.value ?? fitScale.value);
const imgSize = computed(() => (natural.value ? { width: `${natural.value.w * scale.value}px`, height: `${natural.value.h * scale.value}px` } : undefined));

function onLoad(e: Event) {
  const img = e.target as HTMLImageElement;
  // An SVG without width/height reports 0
  natural.value = { w: img.naturalWidth || 300, h: img.naturalHeight || 150 };
}

function step(dir: 1 | -1) {
  const s = scale.value;
  const next = dir > 0 ? STEPS.find((v) => v > s + 0.001) : [...STEPS].reverse().find((v) => v < s - 0.001);
  zoom.value = next ?? s;
}
const toggle = () => (zoom.value = zoom.value === null && fitScale.value < 1 ? 1 : null);

const barBtn = 'inline-grid size-7 place-items-center rounded-md text-muted transition-colors duration-100 enabled:hover:bg-surface-hover enabled:hover:text-fg disabled:opacity-40';
</script>

<template>
  <div class="flex min-h-0 flex-1 flex-col">
    <div ref="frame" class="scroll-thin grid min-h-0 flex-1 overflow-auto bg-sunken/60">
      <p v-if="failed" class="place-self-center text-[13.5px] text-muted">{{ t('files.imageFailed') }}</p>
      <img
        v-else
        :src="src"
        :alt="name"
        class="m-auto max-w-none p-4 box-content [image-rendering:auto]"
        :class="[natural ? '' : 'invisible', zoom === null && fitScale >= 1 ? 'cursor-default' : zoom === null ? 'cursor-zoom-in' : 'cursor-zoom-out']"
        :style="imgSize"
        draggable="false"
        @load="onLoad"
        @error="failed = true"
        @click="toggle"
      />
    </div>
    <footer class="flex h-9 shrink-0 items-center gap-0.5 border-t border-line bg-surface px-2 text-[12px] text-muted">
      <button type="button" :class="barBtn" :aria-label="t('files.zoomOut')" :data-tip="t('files.zoomOut')" :disabled="!natural || scale <= STEPS[0]" @click="step(-1)">
        <Icon name="minus" :size="14" />
      </button>
      <button
        type="button"
        class="h-7 min-w-12 rounded-md px-1.5 font-mono tabular-nums transition-colors duration-100 enabled:hover:bg-surface-hover enabled:hover:text-fg"
        :aria-label="t('files.actualSize')"
        :data-tip="t('files.actualSize')"
        :disabled="!natural"
        @click="zoom = 1"
      >
        {{ Math.round(scale * 100) }}%
      </button>
      <button type="button" :class="barBtn" :aria-label="t('files.zoomIn')" :data-tip="t('files.zoomIn')" :disabled="!natural || scale >= STEPS.at(-1)!" @click="step(1)">
        <Icon name="plus" :size="14" />
      </button>
      <button type="button" :class="barBtn" :aria-label="t('files.fit')" :data-tip="t('files.fit')" :disabled="!natural || zoom === null" @click="zoom = null">
        <Icon name="fit" :size="14" />
      </button>
      <span class="flex-1" />
      <span v-if="natural" class="font-mono tabular-nums">{{ natural.w }} × {{ natural.h }}</span>
      <span class="ml-3 font-mono tabular-nums">{{ formatSize(props.size) }}</span>
    </footer>
  </div>
</template>
