<script setup lang="ts">
import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { computed, onMounted, onUnmounted, ref } from 'vue';
import type { HubState } from './hub-state.ts';
import { body, parts, title, TITLES, updateLine } from './texts.ts';

const state = ref<HubState | null>(null);
// The app logs what it does with the request; the window has nothing to add.
const startUpdate = () => invoke('hub_update').catch(() => {});

const heading = computed(() => (state.value ? title(state.value) : TITLES.loading));
const paragraphs = computed(() => (state.value ? body(state.value).map(parts) : []));
const update = computed(() => (state.value ? updateLine(state.value) : null));
const bad = computed(() => state.value?.kind === 'startFailed');

let unlisten: UnlistenFn | null = null;
let unmounted = false;

onMounted(async () => {
  // An event that arrives while hub_state is on its way is newer than its answer.
  let heard = false;
  try {
    const stop = await listen<HubState>('hub://state', (e) => {
      heard = true;
      state.value = e.payload;
    });
    if (unmounted) {
      stop();
      return;
    }
    unlisten = stop;
    const current = await invoke<HubState>('hub_state');
    if (!heard) state.value = current;
  } catch {
    // Without an answer the window keeps showing the loading state; later events still update it.
  }
});

onUnmounted(() => {
  unmounted = true;
  unlisten?.();
});
</script>

<template>
  <main>
    <h1 :class="{ bad }">{{ heading }}</h1>
    <p v-for="(p, i) in paragraphs" :key="i">
      <template v-for="(part, j) in p" :key="j">
        <code v-if="part.code">{{ part.text }}</code>
        <template v-else>{{ part.text }}</template>
      </template>
    </p>
    <p v-if="update" class="update">
      <span>{{ update.text }}</span>
      <button type="button" :disabled="update.disabled" @click="startUpdate">{{ update.button }}</button>
    </p>
  </main>
</template>

<style>
body {
  margin: 0;
  font-family: system-ui, sans-serif;
  line-height: 1.5;
  color: #1f2328;
  background: #ffffff;
}
main {
  padding: 24px 28px;
}
h1 {
  font-size: 20px;
  margin: 0 0 12px;
}
h1.bad {
  color: #b42318;
}
code {
  font-family: ui-monospace, Consolas, monospace;
  background: #f2f3f5;
  padding: 1px 4px;
  border-radius: 4px;
}
p {
  overflow-wrap: anywhere;
}
.update {
  display: flex;
  align-items: center;
  gap: 12px;
}
button {
  font: inherit;
  padding: 2px 12px;
}
</style>
