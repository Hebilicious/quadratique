<script setup lang="ts" vapor>
import { JokiDialog, JokiDialogClose, JokiDialogContent, JokiDialogTitle } from "joki-ui";

import { keyLabel, SHORTCUTS } from "../keys/keys.ts";
import { useWorkspace } from "../workspace.ts";

defineProps<{ readonly open: boolean }>();
const { keys } = useWorkspace();

function closed(open: boolean): void {
  if (!open) {
    keys.send({ type: "close" });
  }
}
</script>

<template>
  <JokiDialog :open="open" @update:open="closed">
    <JokiDialogContent class="dialog help" has-title>
      <div class="dialog-head">
        <JokiDialogTitle class="dialog-title">Keyboard shortcuts</JokiDialogTitle>
        <JokiDialogClose class="ghost-button" autofocus>Close <kbd>Esc</kbd></JokiDialogClose>
      </div>
      <dl class="shortcuts">
        <template v-for="shortcut in SHORTCUTS" :key="shortcut.does">
          <dt>
            <template v-for="(key, index) in shortcut.keys" :key="key">
              <kbd>{{ keyLabel(key) }}</kbd><span
                v-if="index < shortcut.keys.length - 1"
                class="muted"
              > {{ shortcut.join }} </span>
            </template>
          </dt>
          <dd>{{ shortcut.does }}</dd>
        </template>
      </dl>
      <p class="muted">Shortcuts do not fire while you type in a field. In a field, <kbd>Esc</kbd
        > cancels.</p>
    </JokiDialogContent>
  </JokiDialog>
</template>
