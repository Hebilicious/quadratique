<script setup lang="ts" vapor>
import MarkdownInline from "./markdown-inline.vue";
import type { Item } from "./markdown.ts";

defineProps<{ readonly items: readonly Item[] }>();
</script>

<template>
  <li v-for="(item, i) in items" :key="i" :class="{ task: item.checked !== undefined }">
    <input
      v-if="item.checked !== undefined"
      type="checkbox"
      disabled
      :checked="item.checked"
      :aria-label="item.text"
    />
    <MarkdownInline :text="item.text" />
  </li>
</template>
