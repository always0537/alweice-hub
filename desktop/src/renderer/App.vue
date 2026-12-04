<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import type { HubState } from '../hub-state.ts';
import { body, notice, parts, title, TITLES } from './texts.ts';

const state = ref<HubState | null>(null);

const heading = computed(() => (state.value ? title(state.value) : TITLES.loading));
const paragraphs = computed(() => (state.value ? body(state.value).map(parts) : []));
const notices = computed(() => {
  const s = state.value;
  return s ? s.notices.map((n) => parts(notice(n, s))) : [];
});
const bad = computed(() => {
  const k = state.value?.kind;
  return k === 'foreign' || k === 'startFailed' || k === 'incompatible';
});

onMounted(() => {
  window.hub.onState((s) => {
    state.value = s;
    document.title = title(s);
  });
  window.hub.refresh();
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
    <ul v-if="notices.length > 0" class="notices">
      <li v-for="(n, i) in notices" :key="i">
        <template v-for="(part, j) in n" :key="j">
          <code v-if="part.code">{{ part.text }}</code>
          <template v-else>{{ part.text }}</template>
        </template>
      </li>
    </ul>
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
.notices {
  margin: 16px 0 0;
  padding: 12px 16px 12px 32px;
  background: #fff8e6;
  border-radius: 6px;
  overflow-wrap: anywhere;
}
</style>
