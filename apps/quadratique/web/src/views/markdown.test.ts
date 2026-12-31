import { expect, test } from "vitest";

import { inlineParts, linkedParts, markdownBlocks } from "./markdown.ts";

test("prose, headings, lists, tasks, quotes and pipe tables keep their structure", () => {
  const blocks = markdownBlocks(
    [
      "# Rollout",
      "## Phase one",
      "### Who",
      "First line",
      "Second line",
      "",
      "- [x] Review",
      "- [ ] Ship",
      "- Other",
      "3. Watch",
      "4. Report",
      "> First",
      "> Second",
      "| Owner | Task |",
      "| :--- | ---: |",
      "| Em | OBS-123 |",
    ].join("\r\n"),
  );
  expect(blocks).toEqual([
    { kind: "heading", level: 1, text: "Rollout" },
    { kind: "heading", level: 2, text: "Phase one" },
    { kind: "heading", level: 3, text: "Who" },
    { kind: "paragraph", text: "First line\nSecond line" },
    {
      kind: "list",
      start: undefined,
      items: [
        { checked: true, text: "Review" },
        { checked: false, text: "Ship" },
        { text: "Other" },
      ],
    },
    { kind: "list", start: 3, items: [{ text: "Watch" }, { text: "Report" }] },
    { kind: "quote", text: "First\nSecond" },
    { kind: "table", header: ["Owner", "Task"], rows: [["Em", "OBS-123"]] },
  ]);
});

test("subheadings and ordered checklists retain their levels and task states", () => {
  expect(
    markdownBlocks("#### Phase\n##### Team\n###### Owner\n2. [x] Review\n3. [ ] Ship"),
  ).toEqual([
    { kind: "heading", level: 4, text: "Phase" },
    { kind: "heading", level: 5, text: "Team" },
    { kind: "heading", level: 6, text: "Owner" },
    {
      kind: "list",
      start: 2,
      items: [
        { checked: true, text: "Review" },
        { checked: false, text: "Ship" },
      ],
    },
  ]);
});

test("inline and fenced code stay literal, including issue keys and HTML", () => {
  const source = "<script>alert(1)</script>\n# OBS-123\n- [ ] http://example.com";
  expect(markdownBlocks("```html\n" + source + "\n```")).toEqual([{ kind: "code", text: source }]);
  expect(inlineParts("**bold** *italic* _also_ `QUA-12`")).toEqual([
    { kind: "strong", text: "bold" },
    { kind: "text", text: " " },
    { kind: "em", text: "italic" },
    { kind: "text", text: " " },
    { kind: "em", text: "also" },
    { kind: "text", text: " " },
    { kind: "code", text: "QUA-12" },
  ]);
  expect(inlineParts("**QUADRATIQUE_TOKEN** *snake_case* foo_bar_baz")).toEqual([
    { kind: "strong", text: "QUADRATIQUE_TOKEN" },
    { kind: "text", text: " " },
    { kind: "em", text: "snake_case" },
    { kind: "text", text: " foo_bar_baz" },
  ]);
});

test("HTML and unsafe schemes stay text, only web links and issue routes are clickable", () => {
  const unsafe =
    "<img src=x onerror=alert(1)> [click](javascript:alert(1)) [bad](data:text/html,hello)";
  expect(inlineParts(unsafe)).toEqual([{ kind: "text", text: unsafe }]);
  expect(linkedParts(unsafe)).toEqual([{ kind: "text", text: unsafe }]);
  expect(inlineParts("[Guide](https://example.com/a_b_c)")).toEqual([
    { kind: "link", text: "Guide", href: "https://example.com/a_b_c" },
  ]);
  expect(linkedParts("OBS-123, BIZ-4 QUA-12. https://example.com/OBS-123. fooOBS-1 QUA-0")).toEqual(
    [
      { kind: "issue", text: "OBS-123", href: "/issues/OBS-123" },
      { kind: "text", text: ", " },
      { kind: "issue", text: "BIZ-4", href: "/issues/BIZ-4" },
      { kind: "text", text: " " },
      { kind: "issue", text: "QUA-12", href: "/issues/QUA-12" },
      { kind: "text", text: ". " },
      { kind: "link", text: "https://example.com/OBS-123" },
      { kind: "text", text: ". fooOBS-1 QUA-0" },
    ],
  );
});
