<script setup lang="ts" vapor>
import { JokiDialog, JokiDialogContent } from "joki-ui";
import { onScopeDispose, shallowRef, watch } from "vue";
import { createActor, type Actor } from "xstate";

import type { Project } from "../board/model.ts";
import { createMachine, newIssue } from "../edit/create.machine.ts";
import { useWorkspace } from "../workspace.ts";
import CreateForm from "./create-form.vue";
import { labelsOf } from "./present.ts";

const props = defineProps<{
  readonly open: boolean;
  readonly project: Project | undefined;
}>();
const { board, keys, quadratique } = useWorkspace();

function startForm(): Actor<ReturnType<typeof createMachine>> {
  const projects = board.getSnapshot().context.projects;
  const form = createActor(
    createMachine({
      create: async (draft, signal) =>
        await quadratique.create(newIssue(draft, labelsOf(draft.labels)), signal),
      parents: async (project, signal) => await quadratique.matching({ project }, signal),
      created: (issue) => {
        keys.send({ type: "created", issue: issue.id });
        keys.send({ type: "close" });
      },
      dismissed: () => {
        keys.send({ type: "close" });
      },
    }),
    { input: { project: props.project?.key ?? projects[0]?.key ?? "" } },
  );
  form.start();
  return form;
}

/** Each opening starts an empty form; closing stops it. */
const form = shallowRef<Actor<ReturnType<typeof createMachine>>>();
watch(
  () => props.open,
  (open) => {
    form.value?.stop();
    form.value = open ? startForm() : undefined;
  },
  { immediate: true },
);
onScopeDispose(() => {
  form.value?.stop();
});

/** Escape and a press on the backdrop dismiss the form, which closes the dialog unless it is submitting. */
function closed(open: boolean): void {
  if (!open) {
    form.value?.send({ type: "dismiss" });
  }
}
</script>

<template>
  <JokiDialog :open="open" @update:open="closed">
    <JokiDialogContent class="dialog create" has-title>
      <CreateForm v-if="form !== undefined" :form="form" />
    </JokiDialogContent>
  </JokiDialog>
</template>
