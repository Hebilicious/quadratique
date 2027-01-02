<script setup lang="ts" vapor>
import { computed } from "vue";

import MarkdownInline from "./markdown-inline.vue";
import MarkdownItems from "./markdown-items.vue";
import { markdownBlocks } from "./markdown.ts";

const props = defineProps<{ readonly text: string }>();
const blocks = computed(() => markdownBlocks(props.text));
</script>

<template>
  <div class="markdown">
    <template v-for="(block, index) in blocks" :key="index">
      <template v-if="block.kind === 'heading'">
        <h1 v-if="block.level === 1"><MarkdownInline :text="block.text" /></h1>
        <h2 v-else-if="block.level === 2"><MarkdownInline :text="block.text" /></h2>
        <h3 v-else-if="block.level === 3"><MarkdownInline :text="block.text" /></h3>
        <h4 v-else-if="block.level === 4"><MarkdownInline :text="block.text" /></h4>
        <h5 v-else-if="block.level === 5"><MarkdownInline :text="block.text" /></h5>
        <h6 v-else><MarkdownInline :text="block.text" /></h6>
      </template>
      <pre v-else-if="block.kind === 'code'"><code>{{ block.text }}</code></pre>
      <blockquote v-else-if="block.kind === 'quote'"><MarkdownInline :text="block.text" /></blockquote>
      <template v-else-if="block.kind === 'list'">
        <ol v-if="block.start !== undefined" :start="block.start">
          <MarkdownItems :items="block.items" />
        </ol>
        <ul v-else><MarkdownItems :items="block.items" /></ul>
      </template>
      <div v-else-if="block.kind === 'table'" class="table-scroll">
        <table>
          <thead><tr><th v-for="(cell, i) in block.header" :key="i" scope="col"
                ><MarkdownInline :text="cell" /></th></tr></thead>
          <tbody>
            <tr v-for="(row, i) in block.rows" :key="i">
              <td v-for="(cell, j) in row" :key="j"><MarkdownInline :text="cell" /></td>
            </tr>
          </tbody>
        </table>
      </div>
      <p v-else><MarkdownInline :text="block.text" /></p>
    </template>
  </div>
</template>
