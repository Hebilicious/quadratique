<script setup lang="ts" vapor>
import { computed, nextTick, watch } from "vue";

import { waitingCount, type AgentWork, type NowView } from "../board/now.ts";
import NowIssue from "./now-issue.vue";
import { actorDetails, worktreeBesideName } from "./present.ts";
import UiIcon from "./ui-icon.vue";

const props = defineProps<{
  readonly now: NowView;
  readonly state: "loading" | "ready" | "failed";
  readonly section: "agents" | "waiting";
}>();
const emit = defineEmits<{ retry: [] }>();

const named = computed(() =>
  props.now.assigned.some(
    (issue) => issue.assignee?.kind === "human" && issue.assignee.user !== undefined,
  ),
);
const queues = computed(
  () =>
    [
      {
        name: named.value ? "Human assignments" : "Assigned to you",
        items: props.now.assigned,
        empty: "Nothing is assigned to you.",
        mode: "assigned",
      },
      {
        name: "Waiting for review or merge",
        items: props.now.review,
        empty: "Nothing waits for a review or a merge.",
        mode: "review",
      },
    ] as const,
);

function holderLabel(agent: AgentWork): string {
  const worktree = worktreeBesideName(agent.holder.name, agent.worktree);
  return worktree === undefined ? agent.holder.name : `${agent.holder.name} in ${worktree}`;
}

watch(
  () => props.section,
  async (section) => {
    await nextTick();
    document.getElementById(`now-${section}`)?.focus();
  },
  { immediate: true },
);
</script>

<template>
  <p v-if="state === 'failed'" class="empty">
    The now view did not load. <button class="link-button" type="button" @click="emit('retry')"
    >Retry</button>
  </p>
  <div v-else class="now" :aria-busy="state === 'loading'">
    <section class="now-section" aria-labelledby="now-waiting">
      <h2 id="now-waiting" class="now-heading" tabindex="-1">
        {{ named ? "Needs human input" : "Waits on you" }} <span class="group-count">{{
          waitingCount(now)
        }}</span>
      </h2>
      <div class="now-columns">
        <section
          v-for="queue in queues"
          :key="queue.mode"
          class="now-block"
          :aria-label="queue.name"
        >
          <h3 class="now-subheading">
            <UiIcon :name="queue.mode === 'review' ? 'branch' : 'person'" />
            {{ queue.name }} <span class="group-count">{{ queue.items.length }}</span>
          </h3>
          <ul v-if="queue.items.length > 0" class="now-list" :aria-label="queue.name">
            <NowIssue
              v-for="issue in queue.items"
              :key="issue.id"
              :issue="issue"
              :mode="queue.mode"
            />
          </ul>
          <p v-else class="field-empty">{{ queue.empty }}</p>
        </section>
      </div>
    </section>

    <section class="now-section" aria-labelledby="now-agents">
      <h2 id="now-agents" class="now-heading" tabindex="-1">
        What every agent is doing <span class="group-count">{{ now.agents.length }}</span>
      </h2>
      <p v-if="now.agents.length === 0" class="field-empty">No agent holds an issue.</p>
      <div v-else class="agents">
        <section
          v-for="agent in now.agents"
          :key="`${agent.holder.name} ${agent.worktree}`"
          class="agent"
          :aria-label="holderLabel(agent)"
        >
          <h3 class="agent-name">
            <UiIcon name="agent" /> <span class="agent-holder" :title="holderLabel(agent)">{{
              holderLabel(agent)
            }}</span>
            <span v-for="part in actorDetails(agent.holder)" :key="part" class="claim-part">{{
              part
            }}</span>
          </h3>
          <ul class="now-list" :aria-label="`${holderLabel(agent)} holds`">
            <NowIssue v-for="issue in agent.issues" :key="issue.id" :issue="issue" mode="agent" />
          </ul>
        </section>
      </div>
    </section>
  </div>
</template>
