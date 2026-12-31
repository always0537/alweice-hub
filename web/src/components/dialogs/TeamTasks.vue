<script setup lang="ts">
import { teamTasks } from '../../teamTasks'
import TeamTaskDialog from './TeamTaskDialog.vue'
</script>

<template>
  <TeamTaskDialog v-for="task in teamTasks.asked.slice(0, 1)" :key="task.id" :task="task" />
</template>
