<script setup lang="ts" vapor>
import { computed, inject } from "vue";

import { dueDate, todayKey } from "./due.ts";

const props = defineProps<{ readonly value: string; readonly resolved?: boolean }>();
const today = inject(todayKey);
const due = computed(() => dueDate(props.value, today?.value ?? new Date(), props.resolved));
</script>

<template>
  <time class="due" :datetime="value" :data-state="due.state">
    {{ due.state === "overdue" ? "Overdue" : "Due" }} {{ due.label }}
  </time>
</template>
