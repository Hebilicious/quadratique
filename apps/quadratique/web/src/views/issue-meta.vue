<script setup lang="ts" vapor>
import { computed } from "vue";

import type { IssueSummary } from "../board/model.ts";
import { isResolved } from "../board/now.ts";
import DueDate from "./due-date.vue";
import { assigneeLabel, worktreeBesideName } from "./present.ts";
import UiIcon from "./ui-icon.vue";

const props = defineProps<{ readonly issue: IssueSummary; readonly compact?: boolean }>();
const claim = computed(() => (props.compact ? undefined : props.issue.claim));
const worktree = computed(() =>
  claim.value === undefined
    ? undefined
    : worktreeBesideName(claim.value.holder.name, claim.value.worktree),
);
</script>

<template>
  <span
    v-if="
      (!compact && issue.labels.length > 0) ||
      claim !== undefined ||
      issue.assignee !== undefined ||
      issue.milestone !== undefined ||
      issue.due !== undefined
    "
    class="meta"
  >
    <template v-if="!compact">
      <span v-for="label in issue.labels" :key="label" class="label" :title="label">{{
        label
      }}</span>
    </template>
    <span
      v-if="issue.milestone !== undefined"
      class="milestone"
      :title="`Milestone: ${issue.milestone}`"
    ><span>{{ issue.milestone }}</span></span>
    <DueDate
      v-if="issue.due !== undefined"
      :value="issue.due"
      :resolved="isResolved(issue.category)"
    />
    <span
      v-if="issue.assignee !== undefined"
      class="assignee"
      :data-kind="issue.assignee.kind"
      :data-user="issue.assignee.kind === 'human' ? issue.assignee.user : undefined"
      :title="assigneeLabel(issue.assignee)"
    >
      <UiIcon :name="issue.assignee.kind === 'human' ? 'person' : 'agent'" />
      <span>{{ assigneeLabel(issue.assignee) }}</span>
    </span>
    <span
      v-if="claim !== undefined"
      class="claim"
      :title="`${claim.holder.name} holds it on ${claim.branch} in ${claim.worktree}`"
    >
      <UiIcon name="branch" />
      <span class="claim-holder">{{ claim.holder.name }}</span>
      <span class="claim-branch">{{ claim.branch }}</span>
      <span v-if="worktree !== undefined" class="claim-worktree">{{ worktree }}</span>
    </span>
  </span>
</template>
