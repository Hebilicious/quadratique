import { LIMITS, paths } from "../route.ts";
import { isWebAddress, textParts, type TextPart } from "./present.ts";

const ISSUE_KEY = new RegExp(`\\b${LIMITS.issueId.replace(/^\^|\$$/gu, "")}\\b`, "gu");

type LinkedPart = TextPart | { kind: "issue"; text: string; href: string };

export function linkedParts(text: string): LinkedPart[] {
  const parts: LinkedPart[] = [];
  for (const part of textParts(text)) {
    if (part.kind === "link") {
      parts.push(part);
      continue;
    }
    let start = 0;
    for (const match of part.text.matchAll(ISSUE_KEY)) {
      if (start < match.index) {
        parts.push({ kind: "text", text: part.text.slice(start, match.index) });
      }
      parts.push({ kind: "issue", text: match[0], href: paths.issue(match[0]) });
      start = match.index + match[0].length;
    }
    if (start < part.text.length) {
      parts.push({ kind: "text", text: part.text.slice(start) });
    }
  }
  return parts;
}

type Inline =
  | { kind: "text" | "strong" | "em" | "code"; text: string }
  | { kind: "link"; text: string; href: string };

export function inlineParts(text: string): Inline[] {
  const parts: Inline[] = [];
  const markup =
    /`([^`\n]+)`|\[([^[\]\n]+)\]\((https?:\/\/[^\s<>"'()]+)\)|(?<![\w/])(\*\*|\*)([^\s*\n][^*\n]*?)\4|(?<![\w/])(__|_)([^\s_\n][^_\n]*?)\6(?![\w])/gu;
  let start = 0;
  for (const match of text.matchAll(markup)) {
    const [whole, code, label, href, starMarker, starEmphasis, underMarker, underEmphasis] = match;
    if (match.index > start) {
      parts.push({ kind: "text", text: text.slice(start, match.index) });
    }
    const marker = starMarker ?? underMarker;
    const emphasis = starEmphasis ?? underEmphasis;
    if (code !== undefined) {
      parts.push({ kind: "code", text: code });
    } else if (label !== undefined && href !== undefined && isWebAddress(href)) {
      parts.push({ kind: "link", text: label, href });
    } else if (marker !== undefined && emphasis !== undefined) {
      parts.push({ kind: marker.length === 2 ? "strong" : "em", text: emphasis });
    } else {
      parts.push({ kind: "text", text: whole });
    }
    start = match.index + whole.length;
  }
  if (start < text.length) {
    parts.push({ kind: "text", text: text.slice(start) });
  }
  return parts;
}

export type Item = { text: string; checked: boolean | undefined };
type Block =
  | { kind: "paragraph" | "quote" | "code"; text: string }
  | { kind: "heading"; level: number; text: string }
  | { kind: "list"; start: number | undefined; items: Item[] }
  | { kind: "table"; header: string[]; rows: string[][] };

const cells = (line: string) =>
  line
    .trim()
    .replace(/^\||\|$/gu, "")
    .split("|")
    .map((cell) => cell.trim());
const item = /^\s*(?:[-+*]|(\d{1,9})[.)])\s+(?:\[([ xX])\]\s+)?(.*)$/u;

export function markdownBlocks(text: string): Block[] {
  const lines = text.split(/\r?\n/u);
  const blocks: Block[] = [];
  let at = 0;
  let paragraph: string[] = [];
  function flush(): void {
    if (paragraph.length > 0) {
      blocks.push({ kind: "paragraph", text: paragraph.join("\n") });
      paragraph = [];
    }
  }

  while (at < lines.length) {
    const line = lines[at++] ?? "";
    const heading = /^(#{1,6})\s+(.+)$/u.exec(line);
    const first = item.exec(line);
    const separator = lines[at] ?? "";
    if (line.trim() === "") {
      flush();
    } else if (line.startsWith("```")) {
      flush();
      const start = at;
      while (at < lines.length && lines[at]?.trim() !== "```") {
        at++;
      }
      blocks.push({ kind: "code", text: lines.slice(start, at).join("\n") });
      at++;
    } else if (heading?.[1] !== undefined && heading[2] !== undefined) {
      flush();
      blocks.push({ kind: "heading", level: heading[1].length, text: heading[2] });
    } else if (line.startsWith(">")) {
      flush();
      const quote = [line.slice(1).trimStart()];
      while (lines[at]?.startsWith(">") === true) {
        quote.push((lines[at++] ?? "").slice(1).trimStart());
      }
      blocks.push({ kind: "quote", text: quote.join("\n") });
    } else if (first !== null) {
      flush();
      const items: Item[] = [];
      const start = first[1] === undefined ? undefined : Number(first[1]);
      let current = first;
      for (;;) {
        items.push({
          text: current[3] ?? "",
          checked: current[2] === undefined ? undefined : current[2] !== " ",
        });
        const next = item.exec(lines[at] ?? "");
        if (next === null || (next[1] === undefined) !== (start === undefined)) {
          break;
        }
        current = next;
        at++;
      }
      blocks.push({ kind: "list", start, items });
    } else if (
      line.includes("|") &&
      separator.includes("|") &&
      cells(separator).every((cell) => /^:?-+:?$/u.test(cell)) &&
      cells(line).length === cells(separator).length
    ) {
      flush();
      at++;
      const rows: string[][] = [];
      while (lines[at]?.includes("|") === true) {
        rows.push(cells(lines[at++] ?? ""));
      }
      blocks.push({ kind: "table", header: cells(line), rows });
    } else {
      paragraph.push(line);
    }
  }
  flush();
  return blocks;
}
