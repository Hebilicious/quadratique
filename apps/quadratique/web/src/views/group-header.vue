<script setup lang="ts" vapor>
import type { Group } from "../board/view.ts";
import { fillStyle } from "./pointer.ts";
import PriorityIcon from "./priority-icon.vue";

defineProps<{ readonly group: Group; readonly heading: "group-header" | "column-header" }>();
</script>

<template>
  <h2 :class="heading">
    <span
      v-if="group.tone.kind === 'category'"
      class="status-icon"
      :data-category="group.tone.category"
      :style="fillStyle(group.tone.fill)"
      aria-hidden="true"
    ></span>
    <PriorityIcon
      v-else-if="group.tone.kind === 'priority'"
      :priority="group.tone.priority"
      decorative
    />
    <span class="group-name" :title="group.name">{{ group.name }}</span>
    <span class="group-count">{{ group.issues.length }}</span>
  </h2>
</template>
