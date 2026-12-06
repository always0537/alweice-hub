<script setup lang="ts">
import { onMounted, ref } from 'vue';
import { DRAG_PROTOTYPE as T } from './texts.ts';

const proto = ref<{ dir: string; names: string[] } | null>(null);
const label = ref('');
const lastDrop = ref('');

const sep = () => (proto.value && proto.value.dir.includes('\\') ? '\\' : '/');

function dragStart(event: DragEvent, name: string) {
  event.preventDefault();
  if (!proto.value) return;
  window.hub.startFileDrag([proto.value.dir + sep() + name]);
}

function dragOver(event: DragEvent) {
  event.preventDefault();
  // startDrag offers only copy and link: a 'move' here would cancel the drop
  if (event.dataTransfer) event.dataTransfer.dropEffect = 'copy';
  label.value = event.shiftKey ? T.move : T.copy;
}

async function drop(event: DragEvent) {
  event.preventDefault();
  label.value = '';
  const files = [...(event.dataTransfer?.files ?? [])];
  const paths = files.map((f) => window.hub.pathForFile(f));
  const hubDrag = paths.length > 0 ? await window.hub.isHubDrag(paths) : false;
  const line = `drop paths=${JSON.stringify(paths)} hub=${hubDrag} shift=${event.shiftKey}`;
  lastDrop.value = line;
  window.hub.dragLog(line);
}

onMounted(() => {
  window.hub.dragPrototype().then(
    (p) => (proto.value = p),
    () => {},
  );
});
</script>

<template>
  <section v-if="proto" class="drag-prototype">
    <div id="drag-a" class="box">
      <strong>A</strong>
      <div v-for="n in proto.names" :key="n" class="item" draggable="true" @dragstart="dragStart($event, n)">{{ n }}</div>
    </div>
    <div id="drag-b" class="box" @dragover="dragOver" @dragleave="label = ''" @drop="drop">
      <strong>B</strong>
      <div class="label">{{ label }}</div>
      <div class="result">{{ lastDrop }}</div>
    </div>
  </section>
</template>

<style>
.drag-prototype {
  display: flex;
  gap: 12px;
  padding: 0 28px 24px;
}
.drag-prototype .box {
  flex: 1;
  min-height: 120px;
  border: 1px dashed #8c959f;
  border-radius: 6px;
  padding: 8px;
  overflow-wrap: anywhere;
}
.drag-prototype .item {
  cursor: grab;
  padding: 2px 4px;
}
.drag-prototype .label {
  font-weight: 600;
}
</style>
