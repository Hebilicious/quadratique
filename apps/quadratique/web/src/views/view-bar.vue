<script setup lang="ts" vapor>
import { computed, nextTick, ref, watchEffect } from "vue";

import type { Category, WorkflowStatus } from "../board/model.ts";
import {
  nameProblem,
  refusalOf,
  savedViewOf,
  writeState,
  type SavedView,
} from "../board/saved-views.machine.ts";
import {
  GROUPINGS,
  isFiltered,
  isGrouping,
  NO_FILTER,
  PRIORITY_ORDER,
  type Filter,
  statusFill,
} from "../board/view.ts";
import { GROUPING_NAMES } from "../keys/menu.ts";
import {
  assigneeOf,
  assigneeText,
  firstCharacters,
  LIMITS,
  withQuery,
  type Route,
} from "../route.ts";
import { useSnapshot } from "../use-actor.ts";
import { useWorkspace } from "../workspace.ts";
import { fillStyle } from "./pointer.ts";
import { priorityLabel, viewProblemText, withSelected } from "./present.ts";
import PriorityIcon from "./priority-icon.vue";
import SelectField from "./select-field.vue";
import UiIcon from "./ui-icon.vue";

const props = defineProps<{
  readonly route: Extract<Route, { view: "list" | "board" }>;
  readonly statuses: readonly WorkflowStatus[];
  readonly labels: readonly string[];
  readonly humans: readonly string[];
  readonly roles: readonly string[];
  readonly views: readonly SavedView[];
}>();
const { router, savedViews } = useWorkspace();
const savedSnapshot = useSnapshot(savedViews);

const CATEGORIES: readonly { readonly category: Category; readonly name: string }[] = [
  { category: "backlog", name: "Backlog" },
  { category: "unstarted", name: "Not started" },
  { category: "started", name: "Started" },
  { category: "completed", name: "Completed" },
  { category: "canceled", name: "Canceled" },
];

const filter = computed(() => props.route.query.filter);
const filtered = computed(() => isFiltered(filter.value));
const statusCount = computed(() => filter.value.statuses.length + filter.value.categories.length);
const statusChoices = computed(
  (): readonly { key: string; name: string; category?: Category; fill?: number | undefined }[] => [
    ...props.statuses.map((status) => ({
      ...status,
      fill: statusFill(props.statuses, status.key),
    })),
    ...filter.value.statuses
      .filter((key) => !props.statuses.some((status) => status.key === key))
      .map((key) => ({ key, name: key })),
  ],
);
const statusesFull = computed(() => filter.value.statuses.length >= LIMITS.statuses);
const labelsFull = computed(() => filter.value.labels.length >= LIMITS.labels);
const labelChoices = computed(() =>
  [...new Set([...props.labels, ...filter.value.labels])].toSorted(),
);

function setFilter(next: Filter): void {
  router.replace(withQuery(props.route, { ...props.route.query, filter: next }));
}

function toggled<T>(values: readonly T[], value: T): readonly T[] {
  return values.includes(value) ? values.filter((each) => each !== value) : [...values, value];
}

function group(value: string): void {
  if (isGrouping(value)) {
    router.go(withQuery(props.route, { ...props.route.query, group: value }));
  }
}

const assigneeHumans = computed(() => {
  const selected = filter.value.assignee;
  return withSelected(props.humans, selected?.kind === "human" ? selected.user : undefined);
});
const assigneeRoles = computed(() => {
  const chosen = filter.value.assignee;
  return withSelected(props.roles, chosen?.kind === "role" ? chosen.role : undefined);
});

const groupings = GROUPINGS.map((grouping) => ({
  value: grouping,
  label: GROUPING_NAMES[grouping],
}));
const assignees = computed(() => [
  { value: "", label: "Any assignee" },
  { value: "nobody", label: "Assigned to nobody" },
  { value: "human", label: "Any human" },
  ...assigneeHumans.value.map((user) => ({
    value: assigneeText({ kind: "human", user }),
    label: `Assigned to ${user}`,
  })),
  ...assigneeRoles.value.map((role) => ({
    value: assigneeText({ kind: "role", role }),
    label: `Role ${role}`,
  })),
]);
const CLAIMS = [
  { value: "", label: "Claimed or not" },
  { value: "mine", label: "Claimed by you" },
  { value: "any", label: "Claimed by anyone" },
  { value: "none", label: "Claimed by nobody" },
];
const READINESS = [
  { value: "", label: "Ready or not" },
  { value: "true", label: "Ready" },
  { value: "false", label: "Not ready" },
];

function assignee(value: string): void {
  setFilter({ ...filter.value, assignee: assigneeOf(value) });
}

function claim(value: string): void {
  setFilter({
    ...filter.value,
    claim: value === "mine" || value === "any" || value === "none" ? value : undefined,
  });
}

function ready(value: string): void {
  setFilter({ ...filter.value, ready: value === "" ? undefined : value === "true" });
}

function search(event: Event): void {
  if (event.target instanceof HTMLInputElement) {
    const field = event.target;
    const text = firstCharacters(field.value, LIMITS.text);
    if (text !== field.value) {
      field.value = text;
    }
    setFilter({ ...filter.value, text });
  }
}

function leaveSearch(event: KeyboardEvent): void {
  if (event.key === "Escape" && event.target instanceof HTMLInputElement) {
    event.preventDefault();
    event.target.blur();
  }
}

type Saving = { readonly kind: "closed" } | { readonly kind: "naming"; readonly name: string };
const SAVE_FORM = "save";
const saving = ref<Saving>({ kind: "closed" });
const saveProblem = computed(() =>
  saving.value.kind === "naming" && saving.value.name.trim().length === 0
    ? nameProblem(props.views, "", undefined)
    : undefined,
);
const replacing = computed(() => {
  const current = saving.value;
  return current.kind === "naming"
    ? props.views.find(
        (view) => view.name.trim().toLowerCase() === current.name.trim().toLowerCase(),
      )
    : undefined;
});

const saveState = computed(() => writeState(savedSnapshot.value, SAVE_FORM));
const notSaved = computed(() =>
  saving.value.kind === "naming" ? refusalOf(savedSnapshot.value, SAVE_FORM) : undefined,
);
const submitted = ref(false);
watchEffect(() => {
  if (!submitted.value || saveState.value === "pending") {
    return;
  }
  submitted.value = false;
  if (saveState.value === "idle") {
    void closeSaving();
  }
});

async function startSaving(): Promise<void> {
  saving.value = {
    kind: "naming",
    name: savedViewOf(props.views, props.route.scope, filter.value)?.name ?? "",
  };
  await nextTick();
  document.getElementById("view-name")?.focus();
}

function save(event: Event): void {
  event.preventDefault();
  if (saving.value.kind !== "naming" || saveProblem.value !== undefined) {
    return;
  }
  savedViews.send({
    type: "save",
    form: SAVE_FORM,
    name: saving.value.name,
    scope: props.route.scope,
    filter: filter.value,
    replace: replacing.value?.id,
  });
  submitted.value = true;
}

async function closeSaving(): Promise<void> {
  savedViews.send({ type: "forget", form: SAVE_FORM });
  saving.value = { kind: "closed" };
  await nextTick();
  document.getElementById("save-view")?.focus();
}

function nameInput(event: Event): void {
  if (event.target instanceof HTMLInputElement) {
    savedViews.send({ type: "forget", form: SAVE_FORM });
    saving.value = { kind: "naming", name: event.target.value };
  }
}

function cancelSaving(event: KeyboardEvent): void {
  if (event.key === "Escape") {
    event.preventDefault();
    void closeSaving();
  }
}
</script>

<template>
  <div class="view-bar" role="toolbar" aria-label="How the issues are shown">
    <label class="bar-field bar-search">
      <UiIcon name="search" />
      <span class="visually-hidden">Search</span>
      <input
        id="filter-text"
        class="bar-input"
        type="search"
        placeholder="Search issues"
        autocomplete="off"
        :value="filter.text"
        @input="search"
        @keydown="leaveSearch"
      />
      <kbd aria-hidden="true">/</kbd>
    </label>
    <div class="bar-field bar-group">
      <UiIcon name="group" />
      <span class="bar-label" aria-hidden="true">Group by</span>
      <SelectField
        look="bar"
        label="Group by"
        :value="route.query.group"
        :options="groupings"
        @change="group"
      />
    </div>
    <span class="bar-divider" aria-hidden="true"></span>
    <details name="filters" class="bar-menu" :data-active="statusCount > 0">
      <summary>Status<span v-if="statusCount > 0" class="bar-count">{{ statusCount }}</span></summary>
      <fieldset class="bar-panel" aria-label="Status">
        <p class="bar-panel-heading">Category</p>
        <label v-for="each in CATEGORIES" :key="each.category" class="bar-check">
          <input
            type="checkbox"
            :checked="filter.categories.includes(each.category)"
            @change="
              setFilter({ ...filter, categories: toggled(filter.categories, each.category) })
            "
          />
          <span class="status-icon" :data-category="each.category" aria-hidden="true"></span>
          {{ each.name }}
        </label>
        <p class="bar-panel-heading">Status</p>
        <p v-if="statusesFull" id="status-cap" class="bar-panel-note">
          At most {{ LIMITS.statuses }} statuses at once: clear one to choose another.
        </p>
        <label v-for="status in statusChoices" :key="status.key" class="bar-check">
          <input
            type="checkbox"
            :checked="filter.statuses.includes(status.key)"
            :disabled="statusesFull && !filter.statuses.includes(status.key)"
            :aria-describedby="statusesFull ? 'status-cap' : undefined"
            @change="setFilter({ ...filter, statuses: toggled(filter.statuses, status.key) })"
          />
          <span
            class="status-icon"
            :data-category="status.category"
            :style="fillStyle(status.fill)"
            aria-hidden="true"
          ></span>
          {{ status.name }}
        </label>
      </fieldset>
    </details>
    <details name="filters" class="bar-menu" :data-active="filter.priorities.length > 0">
      <summary>Priority<span v-if="filter.priorities.length > 0" class="bar-count">{{
          filter.priorities.length
        }}</span></summary>
      <fieldset class="bar-panel" aria-label="Priority">
        <label v-for="priority in PRIORITY_ORDER" :key="priority" class="bar-check">
          <input
            type="checkbox"
            :checked="filter.priorities.includes(priority)"
            @change="setFilter({ ...filter, priorities: toggled(filter.priorities, priority) })"
          />
          <PriorityIcon :priority="priority" decorative />
          {{ priorityLabel(priority) }}
        </label>
      </fieldset>
    </details>
    <details name="filters" class="bar-menu" :data-active="filter.labels.length > 0">
      <summary>Label<span v-if="filter.labels.length > 0" class="bar-count">{{
          filter.labels.length
        }}</span></summary>
      <fieldset class="bar-panel" aria-label="Label">
        <p v-if="labelChoices.length === 0" class="bar-panel-heading">No issue has a label.</p>
        <p v-if="labelsFull" id="label-cap" class="bar-panel-note">
          At most {{ LIMITS.labels }} labels at once: clear one to choose another.
        </p>
        <label v-for="label in labelChoices" :key="label" class="bar-check">
          <input
            type="checkbox"
            :checked="filter.labels.includes(label)"
            :disabled="labelsFull && !filter.labels.includes(label)"
            :aria-describedby="labelsFull ? 'label-cap' : undefined"
            @change="setFilter({ ...filter, labels: toggled(filter.labels, label) })"
          />
          {{ label }}
        </label>
      </fieldset>
    </details>
    <SelectField
      look="bar"
      label="Assignee"
      :active="filter.assignee !== undefined"
      :value="filter.assignee === undefined ? '' : assigneeText(filter.assignee)"
      :options="assignees"
      @change="assignee"
    />
    <SelectField
      look="bar"
      label="Claim"
      :active="filter.claim !== undefined"
      :value="filter.claim ?? ''"
      :options="CLAIMS"
      @change="claim"
    />
    <SelectField
      look="bar"
      label="Ready"
      :active="filter.ready !== undefined"
      :value="filter.ready === undefined ? '' : String(filter.ready)"
      :options="READINESS"
      @change="ready"
    />
    <button v-if="filtered" class="ghost-button" type="button" @click="setFilter(NO_FILTER)"
    >Clear</button>
    <form v-if="saving.kind === 'naming'" class="bar-save" @submit="save" @keydown="cancelSaving">
      <label class="bar-field">
        <span class="visually-hidden">Name of the view</span>
        <input
          id="view-name"
          class="bar-input"
          placeholder="Name of the view"
          autocomplete="off"
          :value="saving.name"
          @input="nameInput"
        />
      </label>
      <p v-if="notSaved !== undefined" class="field-error" role="alert">
        {{ viewProblemText(notSaved, "saved") }}
      </p>
      <button
        class="primary-button"
        type="submit"
        :disabled="saveProblem !== undefined || saveState === 'pending'"
      >
        {{ replacing === undefined ? "Save" : `Replace ${replacing.name}` }}
      </button>
      <button class="ghost-button" type="button" @click="closeSaving">Cancel</button>
    </form>
    <button
      v-else-if="filtered"
      id="save-view"
      class="ghost-button"
      type="button"
      @click="startSaving"
    >Save view</button>
  </div>
</template>
