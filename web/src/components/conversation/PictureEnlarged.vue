<script setup lang="ts">
// A picture an agent showed, filling the window (PRD-24 decision 8). It holds an iframe of its own
// (a new token, its own loads and height, no upper limit); the card's iframe is never moved here.
// Escape pressed inside the picture closes it too (I5). A page that navigates away here closes it
// and is reported (`navigated`), so the card puts its own frame away as well. Focus goes back to
// the card's Enlarge button (`close` leaves that to the card, which knows the button).
import { ref } from 'vue'
import EnlargedDialog from './EnlargedDialog.vue'
import PictureFrame from './PictureFrame.vue'
import { PLACEHOLDER_PX } from './picture'

defineProps<{ id: string; title: string }>()
const emit = defineEmits<{ close: []; navigated: [] }>()

const ready = ref(false)
const height = ref(PLACEHOLDER_PX)
const noLimit = () => Infinity
</script>

<template>
  <EnlargedDialog :title="title" @close="emit('close')">
    <PictureFrame
      :id="id"
      :title="title"
      :max="noLimit"
      enlarged
      :height="height"
      :class="ready ? '' : 'invisible'"
      @ready="ready = true"
      @height="(h) => (height = h)"
      @navigated="emit('navigated')"
      @close="emit('close')"
    />
  </EnlargedDialog>
</template>
