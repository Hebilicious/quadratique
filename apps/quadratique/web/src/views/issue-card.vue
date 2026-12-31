<script setup lang="ts" vapor>
import type { IssueSummary } from "../board/model.ts";
import IssueMeta from "./issue-meta.vue";
import { useIssuePointer, useStatuses } from "./pointer.ts";
import PriorityIcon from "./priority-icon.vue";

const props = defineProps<{
  readonly issue: IssueSummary;
  readonly current: boolean;
  readonly selected: boolean;
  readonly dragging: boolean;
  readonly draggable: boolean;
}>();
const emit = defineEmits<{ dragstart: [event: DragEvent]; dragend: [] }>();
const pointer = useIssuePointer(() => props.issue.id);
const { status, fill } = useStatuses();
</script>

<template>
  <li
    class="card"
    :data-issue="issue.id"
    :tabindex="current ? 0 : -1"
    :aria-current="current ? 'true' : undefined"
    :data-selected="selected"
    :data-dragging="dragging"
    :draggable="draggable ? 'true' : 'false'"
    @click="pointer.point"
    @dblclick="pointer.open"
    @dragstart="emit('dragstart', $event)"
    @dragend="emit('dragend')"
  >
    <div class="card-top">
      <span
        class="status-icon"
        :data-category="issue.category"
        :style="fill(issue)"
        role="img"
        :aria-label="status(issue)"
        :title="status(issue)"
      ></span>
      <a
        class="issue-id"
        :title="issue.id"
        :href="pointer.href"
        tabindex="-1"
        @click="pointer.follow"
      >{{
        issue.id
      }}</a>
      <PriorityIcon :priority="issue.priority" />
      <button
        class="check"
        type="button"
        :aria-pressed="selected"
        :aria-label="`Select ${issue.id}`"
        tabindex="-1"
        @click.stop="pointer.toggle"
      ></button>
    </div>
    <p class="card-title">{{ issue.title }}</p>
    <IssueMeta :issue="issue" />
  </li>
</template>
