<script setup lang="ts" vapor>
import { computed } from "vue";

import LinkedText from "./linked-text.vue";
import { inlineParts } from "./markdown.ts";

const props = defineProps<{ readonly text: string }>();
const parts = computed(() => inlineParts(props.text));
</script>

<template>
  <template v-for="(part, index) in parts" :key="index">
    <code v-if="part.kind === 'code'">{{ part.text }}</code>
    <strong v-else-if="part.kind === 'strong'"><LinkedText :text="part.text" /></strong>
    <em v-else-if="part.kind === 'em'"><LinkedText :text="part.text" /></em>
    <a
      v-else-if="part.kind === 'link'"
      class="text-link"
      :href="part.href"
      target="_blank"
      rel="noopener noreferrer"
    >{{ part.text }}</a>
    <LinkedText v-else :text="part.text" />
  </template>
</template>
