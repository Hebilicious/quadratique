<script setup lang="ts" vapor>
import { paths } from "./icons.ts";

defineProps<{ readonly name: keyof typeof paths }>();
</script>

<template>
  <svg
    class="icon"
    aria-hidden="true"
    viewBox="0 0 16 16"
    fill="none"
    stroke="currentColor"
    stroke-width="1.5"
    stroke-linecap="round"
    stroke-linejoin="round"
  >
    <path :d="paths[name]" />
  </svg>
</template>
