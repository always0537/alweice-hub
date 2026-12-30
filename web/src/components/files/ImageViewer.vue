<script setup lang="ts">
// Always an <img>, SVG included: a browser runs no script of an SVG shown as an image.
import { computed, ref, useTemplateRef, watch } from 'vue'
import { rawUrl } from '../../files/api'
import { baseName } from '../../files/path'
import type { ViewerProps } from '../../files/viewers'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import Icon from '../ui/Icon.vue'

const props = defineProps<ViewerProps>()

const ZOOM_LEVELS = [0.1, 0.25, 0.5, 0.75, 1, 1.5, 2, 3, 4, 6, 8]

const imgEl = useTemplateRef<HTMLImageElement>('img')
const fit = ref(true)
const scale = ref(1)
/** 0 before the picture is loaded, and for an SVG without a size of its own. */
const natural = ref(0)
const retries = ref(0)
const failed = ref(false)
let loaded: string | null = null

const fresh = computed(
  () =>
    `${rawUrl(props.machine, props.path)}&v=${props.version}` +
    (retries.value > 0 ? `&r=${retries.value}` : ''),
)
const src = ref(fresh.value)
watch(fresh, (url) => (src.value = url))

const alt = computed(() => baseName(props.machine, props.path))

function current(): number {
  if (!fit.value) return scale.value
  const width = imgEl.value?.clientWidth ?? 0
  return width > 0 && natural.value > 0 ? width / natural.value : 1
}

const next = () => ZOOM_LEVELS.find((z) => z > current())
const previous = () => [...ZOOM_LEVELS].reverse().find((z) => z < current())

function zoomTo(z: number | undefined) {
  if (z === undefined) return
  scale.value = z
  fit.value = false
}

const style = computed(() =>
  fit.value
    ? { maxWidth: '100%', maxHeight: '100%' }
    : {
        width: `${natural.value * scale.value}px`,
        height: 'auto',
        maxWidth: 'none',
        maxHeight: 'none',
      },
)

function onLoad() {
  natural.value = imgEl.value?.naturalWidth ?? 0
  loaded = src.value
  failed.value = false
}

function onError() {
  if (loaded === null) failed.value = true
  else if (src.value !== loaded) src.value = loaded
}

function retry() {
  failed.value = false
  retries.value++
}
</script>

<template>
  <div class="flex min-h-0 flex-1 flex-col" data-test="image-viewer">
    <div class="flex h-8 shrink-0 items-center justify-end gap-1.5 border-b border-line px-2">
      <button
        type="button"
        class="inline-flex h-6 w-6 items-center justify-center rounded-md text-muted transition-colors duration-100 hover:bg-sunken hover:text-fg disabled:opacity-40 disabled:hover:bg-transparent"
        :disabled="natural === 0 || previous() === undefined"
        :aria-label="texts.zoomOut"
        :data-tip="texts.zoomOut"
        data-test="zoom-out"
        @click="zoomTo(previous())"
      >
        <Icon name="minus" :size="14" />
      </button>
      <span class="min-w-[3.5em] text-center text-[12px] text-muted tabular-nums" data-test="zoom-level">
        {{ fit ? texts.zoomFit : texts.zoomLevel(Math.round(scale * 100)) }}
      </span>
      <button
        type="button"
        class="inline-flex h-6 w-6 items-center justify-center rounded-md text-muted transition-colors duration-100 hover:bg-sunken hover:text-fg disabled:opacity-40 disabled:hover:bg-transparent"
        :disabled="natural === 0 || next() === undefined"
        :aria-label="texts.zoomIn"
        :data-tip="texts.zoomIn"
        data-test="zoom-in"
        @click="zoomTo(next())"
      >
        <Icon name="plus" :size="14" />
      </button>
      <button
        type="button"
        class="inline-flex h-6 shrink-0 items-center rounded-md px-1.5 text-[12px] transition-colors duration-100 hover:bg-sunken hover:text-fg"
        :class="fit ? 'bg-sunken text-fg' : 'text-muted'"
        :aria-pressed="fit"
        data-test="zoom-fit"
        @click="fit = true"
      >
        {{ texts.zoomFit }}
      </button>
    </div>
    <div class="flex min-h-0 flex-1 overflow-auto p-4" data-test="image-scroll">
      <div v-if="failed" class="text-[13.5px] text-muted">
        <p data-test="viewer-error">{{ texts.fileUnreadable }}</p>
        <Btn class="mt-4" data-test="viewer-retry" @click="retry">{{ texts.retry }}</Btn>
      </div>
      <img
        v-else
        ref="img"
        :src="src"
        :alt="alt"
        :style="style"
        :data-zoom="fit ? 'fit' : scale"
        class="m-auto"
        draggable="false"
        data-test="image"
        @load="onLoad"
        @error="onError"
      />
    </div>
  </div>
</template>
