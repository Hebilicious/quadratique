<script setup lang="ts" vapor>
import { priorityLabel } from "./present.ts";

defineProps<{ readonly priority: number; readonly decorative?: boolean }>();
</script>

<template>
  <span
    class="priority"
    :data-priority="priority"
    role="img"
    :aria-hidden="decorative"
    :aria-label="decorative ? undefined : priorityLabel(priority)"
    :title="decorative ? undefined : priorityLabel(priority)"
  ><i></i><i></i><i></i></span>
</template>
