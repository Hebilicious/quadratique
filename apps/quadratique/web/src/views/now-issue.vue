<script setup lang="ts" vapor>
import type { IssueSummary } from "../board/model.ts";
import IssueMeta from "./issue-meta.vue";
import { useIssuePointer, useStatuses } from "./pointer.ts";
import { ago, when, worktreeName } from "./present.ts";
import PriorityIcon from "./priority-icon.vue";

const props = defineProps<{
  readonly issue: IssueSummary;
  readonly mode: "assigned" | "review" | "agent";
}>();
const pointer = useIssuePointer(() => props.issue.id);
const { fill, status } = useStatuses();
</script>

<template>
  <li class="now-item">
    <div class="now-summary">
      <PriorityIcon :priority="issue.priority" />
      <a class="issue-link" :href="pointer.href" @click="pointer.follow">{{ issue.id }}</a>
      <span class="now-title">{{ issue.title }}</span>
    </div>
    <div class="now-context">
      <span class="status-pill"><span
          class="status-icon"
          :data-category="issue.category"
          :style="fill(issue)"
          aria-hidden="true"
        ></span>{{ status(issue) }}</span>
      <IssueMeta :issue="issue" compact />
    </div>
    <div v-if="issue.claim !== undefined && mode !== 'assigned'" class="now-context">
      <span v-if="mode === 'review'">{{ issue.claim.holder.name }}</span>
      <span class="claim-branch">{{ issue.claim.branch }}</span>
      <template v-if="mode === 'agent'">
        <span class="claim-worktree" :title="issue.claim.worktree">{{
          worktreeName(issue.claim.worktree)
        }}</span>
        <span :title="when(issue.claim.since)">since {{ ago(issue.claim.since) }}</span>
      </template>
    </div>
  </li>
</template>
