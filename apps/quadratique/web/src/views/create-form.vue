<script setup lang="ts" vapor>
import { JokiDialogTitle } from "joki-ui";
import { computed } from "vue";
import type { Actor } from "xstate";

import { rolesOf } from "../board/issues.ts";
import { canSubmit, type createMachine, type DraftField } from "../edit/create.machine.ts";
import { useSnapshot } from "../use-actor.ts";
import { useWorkspace } from "../workspace.ts";
import { PRIORITY_CHOICES, failureText, priorityLabel } from "./present.ts";
import SelectField from "./select-field.vue";

const props = defineProps<{ readonly form: Actor<ReturnType<typeof createMachine>> }>();
const { board } = useWorkspace();
const boardSnapshot = useSnapshot(board);
const projects = computed(() => boardSnapshot.value.context.projects);
const snapshot = useSnapshot(props.form);
const draft = computed(() => snapshot.value.context.draft);
const submitting = computed(() => !snapshot.value.matches({ form: "editing" }));
const chosen = computed(() => projects.value.find((each) => each.key === draft.value.project));
const roles = computed(() =>
  rolesOf(boardSnapshot.value.context.issues, boardSnapshot.value.context.now),
);
const error = computed(() => snapshot.value.context.error);

const projectChoices = computed(() =>
  projects.value.map((each) => ({ value: each.key, label: `${each.key} ${each.name}` })),
);
const statusChoices = computed(() => [
  { value: "", label: "Default" },
  ...(chosen.value?.workflow.statuses ?? []).map((each) => ({ value: each.key, label: each.name })),
]);
const priorityChoices = PRIORITY_CHOICES.map((each) => ({
  value: String(each),
  label: priorityLabel(each),
}));
const assigneeChoices = computed(() => [
  { value: "", label: "Nobody" },
  { value: "human", label: "You" },
  ...roles.value.map((role) => ({ value: `role:${role}`, label: `Role ${role}` })),
]);
const parentChoices = computed(() => [
  { value: "", label: "None" },
  ...snapshot.value.context.parents
    .toSorted((left, right) => left.id.localeCompare(right.id, undefined, { numeric: true }))
    .map((each) => ({ value: each.id, label: `${each.id} ${each.title}` })),
]);

function text(event: Event): string {
  const target = event.target;
  return target instanceof HTMLInputElement || target instanceof HTMLTextAreaElement
    ? target.value
    : "";
}

function set(name: DraftField, value: string): void {
  props.form.send({ type: "field", name, value });
}

function dismiss(): void {
  props.form.send({ type: "dismiss" });
}

/** A key a select inside already answered, such as Escape closing its list, is not the form's. */
function onKey(event: KeyboardEvent): void {
  if (event.defaultPrevented) {
    return;
  }
  if (event.key === "Escape") {
    event.preventDefault();
    event.stopPropagation();
    dismiss();
  } else if (
    event.key === "Enter" &&
    (event.metaKey || event.ctrlKey || event.target instanceof HTMLInputElement)
  ) {
    event.preventDefault();
    props.form.send({ type: "submit" });
  }
}
</script>

<template>
  <div class="create-form" :aria-busy="submitting" @keydown="onKey">
    <div class="dialog-head">
      <JokiDialogTitle class="dialog-title">New issue</JokiDialogTitle>
      <div class="inline-choice">
        <span class="muted" aria-hidden="true">in</span>
        <SelectField
          look="choice"
          label="Project"
          :value="draft.project"
          :options="projectChoices"
          :disabled="submitting"
          @change="form.send({ type: 'project', key: $event })"
        />
      </div>
    </div>
    <input
      class="create-title"
      autofocus
      aria-label="Title"
      placeholder="Title"
      maxlength="200"
      :value="draft.title"
      :readonly="submitting"
      @input="set('title', text($event))"
    />
    <textarea
      class="field-input"
      rows="4"
      aria-label="Description"
      placeholder="Description (optional)"
      :value="draft.description"
      :readonly="submitting"
      @input="set('description', text($event))"
    ></textarea>
    <textarea
      class="field-input"
      rows="3"
      aria-label="Acceptance criteria"
      placeholder="Acceptance criteria: when is it done?"
      required
      :value="draft.acceptance"
      :readonly="submitting"
      @input="set('acceptance', text($event))"
    ></textarea>
    <div class="create-fields">
      <div class="choice-label">
        <span aria-hidden="true">Status</span>
        <SelectField
          look="choice"
          label="Status"
          :value="draft.status"
          :options="statusChoices"
          :disabled="submitting"
          @change="set('status', $event)"
        />
      </div>
      <div class="choice-label">
        <span aria-hidden="true">Priority</span>
        <SelectField
          look="choice"
          label="Priority"
          :value="draft.priority"
          :options="priorityChoices"
          :disabled="submitting"
          @change="set('priority', $event)"
        />
      </div>
      <div class="choice-label">
        <span aria-hidden="true">Assignee</span>
        <SelectField
          look="choice"
          label="Assignee"
          :value="draft.assignee"
          :options="assigneeChoices"
          :disabled="submitting"
          @change="set('assignee', $event)"
        />
      </div>
      <div class="choice-label">
        <span aria-hidden="true">Parent</span>
        <SelectField
          look="choice"
          label="Parent"
          :value="draft.parent"
          :options="parentChoices"
          :disabled="submitting"
          searchable
          @change="set('parent', $event)"
        />
      </div>
      <label class="choice-label">
        <span>Labels</span>
        <input
          class="field-input"
          placeholder="web, ui"
          :value="draft.labels"
          :readonly="submitting"
          @input="set('labels', text($event))"
        />
      </label>
    </div>
    <p v-if="error !== undefined && !submitting" class="field-error" role="alert">
      {{ failureText(error) }}
    </p>
    <div class="field-actions">
      <button
        class="primary-button"
        type="button"
        :disabled="!canSubmit(draft) || submitting"
        @click="form.send({ type: 'submit' })"
      >{{ submitting ? "Creating…" : "Create issue" }}</button>
      <button class="ghost-button" type="button" :disabled="submitting" @click="dismiss"
      >Cancel</button>
      <span class="field-hint"><kbd>↵</kbd> in the title or <kbd>Ctrl ↵</kbd> to create</span>
    </div>
  </div>
</template>
