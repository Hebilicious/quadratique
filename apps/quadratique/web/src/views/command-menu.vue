<script setup lang="ts" vapor>
import {
  JokiCommand,
  JokiCommandEmpty,
  JokiCommandInput,
  JokiCommandItem,
  JokiCommandList,
  JokiCommandStatus,
  JokiDialog,
  JokiDialogContent,
} from "joki-ui";
import { computed, nextTick, ref, watch } from "vue";

import { rolesOf } from "../board/issues.ts";
import type { IssueSummary } from "../board/model.ts";
import type { Moment, Surface } from "../keys/keys.machine.ts";
import { targets as targetsOf } from "../keys/keys.machine.ts";
import { keyLabel } from "../keys/keys.ts";
import { matching, menuItems, type MenuItem } from "../keys/menu.ts";
import { switched } from "../route.ts";
import { useSnapshot } from "../use-actor.ts";
import { useWorkspace } from "../workspace.ts";

const props = defineProps<{
  readonly open: boolean;
  readonly surface: Surface;
  readonly moment: Moment;
}>();
const { board, keys, commands, router } = useWorkspace();
const boardSnapshot = useSnapshot(board);
const keysSnapshot = useSnapshot(keys);

const query = ref("");

const targets = computed(() => {
  const { issues, now } = boardSnapshot.value.context;
  return targetsOf(keysSnapshot.value.context)
    .map((id) => issues[id] ?? now[id])
    .filter((issue): issue is IssueSummary => issue !== undefined);
});
const items = computed(() =>
  menuItems({
    projects: boardSnapshot.value.context.projects,
    view: props.surface,
    route: router.route.value,
    targets: props.surface === "other" || props.moment === "past" ? [] : targets.value,
    roles: rolesOf(boardSnapshot.value.context.issues, boardSnapshot.value.context.now),
    query: query.value,
  }),
);
const shown = computed(() => matching(items.value, query.value));

/** Each opening starts from the query the shortcut chose, with the caret after it. */
watch(
  () => props.open,
  (open) => {
    if (!open) {
      return;
    }
    query.value = keys.getSnapshot().context.menuQuery;
    void nextTick(() => {
      const input = document.querySelector(".menu-input");
      if (input instanceof HTMLInputElement) {
        input.setSelectionRange(input.value.length, input.value.length);
      }
    });
  },
  { immediate: true },
);

function close(): void {
  keys.send({ type: "close" });
}

function closed(open: boolean): void {
  if (!open) {
    close();
  }
}

function choose(item: MenuItem): void {
  const { action } = item;
  switch (action.kind) {
    case "go":
      close();
      router.go(action.path);
      return;
    case "switchView": {
      close();
      const other = switched(router.route.value);
      if (other !== undefined) {
        router.go(other);
      }
      return;
    }
    case "create":
      keys.send({ type: "openCreate" });
      return;
    case "help":
      keys.send({ type: "openHelp" });
      return;
    case "search":
      close();
      void nextTick(() => {
        document.getElementById("filter-text")?.focus();
      });
      return;
    case "peek":
      close();
      keys.send({ type: "peekAt", issue: action.issue });
      return;
    case "run":
      close();
      commands.send({ type: "run", commands: action.commands });
      return;
    default: {
      const unhandled: never = action;
      return unhandled;
    }
  }
}

/** Escape closes the menu at once, even with a query typed. */
function onKey(event: KeyboardEvent): void {
  if (event.key === "Escape" && !event.isComposing) {
    event.preventDefault();
    close();
  }
}
</script>

<template>
  <JokiDialog :open="open" @update:open="closed">
    <JokiDialogContent class="dialog menu" aria-label="Command menu">
      <JokiCommand v-if="open" :items="shown" @select="choose">
        <JokiCommandInput
          v-model="query"
          class="menu-input"
          aria-label="Type a command"
          placeholder="Type a command or search…"
          autocomplete="off"
          autofocus
          @keydown="onKey"
        />
        <p v-if="targets.length > 0 && surface !== 'other'" class="menu-context">
          On {{ targets.length === 1 ? targets[0]?.id : `${targets.length} selected issues` }}
        </p>
        <JokiCommandStatus class="visually-hidden" v-slot="{ count }">
          {{ count === 1 ? "1 command" : `${count} commands` }}
        </JokiCommandStatus>
        <JokiCommandList class="menu-list" aria-label="Commands">
          <JokiCommandItem
            v-for="(item, index) in shown"
            :key="item.id"
            class="menu-item"
            :index="index"
          >
            <span class="menu-group">{{ item.group }}</span>
            <span class="menu-label">{{ item.label }}</span>
            <kbd v-if="item.hint !== undefined">{{ keyLabel(item.hint) }}</kbd>
          </JokiCommandItem>
        </JokiCommandList>
        <JokiCommandEmpty class="menu-empty">No command matches.</JokiCommandEmpty>
      </JokiCommand>
    </JokiDialogContent>
  </JokiDialog>
</template>
