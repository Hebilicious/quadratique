<script setup lang="ts" vapor>
import type { IssueSummary } from "../board/model.ts";
import { useIssuePointer, useStatuses } from "./pointer.ts";
import IssueMeta from "./issue-meta.vue";
import PriorityIcon from "./priority-icon.vue";

const props = defineProps<{
  readonly issue: IssueSummary;
  readonly current: boolean;
  readonly selected: boolean;
}>();
const pointer = useIssuePointer(() => props.issue.id);
const { status, fill } = useStatuses();
</script>

<template>
  <li
    class="row"
    :data-issue="issue.id"
    :tabindex="current ? 0 : -1"
    :aria-current="current ? 'true' : undefined"
    :data-selected="selected"
    @click="pointer.point"
    @dblclick="pointer.open"
  >
    <button
      class="check"
      type="button"
      :aria-pressed="selected"
      :aria-label="`Select ${issue.id}`"
      tabindex="-1"
      @click.stop="pointer.toggle"
    ></button>
    <PriorityIcon :priority="issue.priority" />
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
    <span class="issue-title" :title="issue.title">{{ issue.title }}</span>
    <IssueMeta :issue="issue" />
  </li>
</template>
