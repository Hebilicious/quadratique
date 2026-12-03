<script setup lang="ts" vapor>
import {
  JokiSelect,
  JokiSelectContent,
  JokiSelectList,
  JokiSelectOption,
  JokiSelectSearch,
  JokiSelectTrigger,
} from "joki-ui";
import { computed, ref } from "vue";

export interface Choice {
  readonly value: string;
  readonly label: string;
}

const props = defineProps<{
  /** The accessible name of the trigger and its list. */
  readonly label: string;
  readonly value: string;
  readonly options: readonly Choice[];
  readonly disabled?: boolean;
  /** `bar` for the view bar's compact look, `choice` for a form field. */
  readonly look: "bar" | "choice";
  /** The view bar marks a select that filters the list. */
  readonly active?: boolean;
  /** A long list gets a field that narrows it by label. */
  readonly searchable?: boolean;
}>();
const emit = defineEmits<{ change: [value: string] }>();

const chosen = computed(() => props.options.find((option) => option.value === props.value));
const query = ref("");
const shown = computed(() => {
  const words = query.value.trim().toLocaleLowerCase();
  return words === ""
    ? props.options
    : props.options.filter((option) => option.label.toLocaleLowerCase().includes(words));
});

function choose(value: unknown): void {
  if (typeof value === "string") {
    emit("change", value);
  }
}
</script>

<template>
  <JokiSelect
    :model-value="value"
    :options="shown"
    :searchable="searchable === true"
    :disabled="disabled === true"
    :placement="{ align: 'start', offset: 4, padding: 8 }"
    @update:model-value="choose"
    @open-change="query = ''"
  >
    <JokiSelectTrigger
      :class="`${look}-select`"
      :aria-label="label"
      :data-active="active === true"
      :data-value="value"
    >{{ chosen?.label ?? value }}</JokiSelectTrigger>
    <JokiSelectContent class="select-panel">
      <JokiSelectSearch
        v-if="searchable === true"
        v-model="query"
        class="select-search"
        :aria-label="`Search: ${label}`"
        placeholder="Search…"
      />
      <JokiSelectList :aria-label="label">
        <JokiSelectOption
          v-for="(option, index) in shown"
          :key="option.value"
          class="select-option"
          :index="index"
        >{{ option.label }}</JokiSelectOption>
      </JokiSelectList>
      <p v-if="shown.length === 0" class="select-empty">Nothing matches.</p>
    </JokiSelectContent>
  </JokiSelect>
</template>
