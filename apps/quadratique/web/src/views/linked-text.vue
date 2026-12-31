<script setup lang="ts" vapor>
import { computed } from "vue";

import { linkedParts } from "./markdown.ts";
import { useFollow } from "./pointer.ts";

const props = defineProps<{ readonly text: string }>();
const parts = computed(() => linkedParts(props.text));

const follow = useFollow();
</script>

<template>
  <template v-for="(part, index) in parts" :key="index">
    <a
      v-if="part.kind === 'link'"
      class="text-link"
      :href="part.text"
      target="_blank"
      rel="noopener noreferrer"
    >{{ part.text }}</a>
    <a v-else-if="part.kind === 'issue'" class="issue-link" :href="part.href" @click="follow">{{
      part.text
    }}</a>
    <template v-else>{{ part.text }}</template>
  </template>
</template>
