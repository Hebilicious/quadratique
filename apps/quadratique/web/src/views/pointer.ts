import { computed, inject, provide, type InjectionKey, type Ref } from "vue";

import type { Project } from "../board/model.ts";
import { statusFill } from "../board/view.ts";
import { paths } from "../route.ts";
import { useWorkspace } from "../workspace.ts";

function isPlainPrimaryClick(event: MouseEvent): boolean {
  return event.button === 0 && !event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey;
}

export function useFollow() {
  const { router } = useWorkspace();
  return (event: MouseEvent) => {
    const link = event.currentTarget;
    if (link instanceof HTMLAnchorElement && isPlainPrimaryClick(event)) {
      event.preventDefault();
      router.go(link.pathname + link.search + link.hash);
    }
  };
}

export function useIssuePointer(issue: () => string) {
  const { keys, router } = useWorkspace();
  return {
    get href() {
      return paths.issue(issue());
    },
    point: () => {
      keys.send({ type: "point", issue: issue() });
    },
    toggle: () => {
      keys.send({ type: "toggle", issue: issue() });
    },
    open: () => {
      router.go(paths.issue(issue()));
    },
    follow: (event: MouseEvent) => {
      if (!isPlainPrimaryClick(event)) {
        return;
      }
      event.preventDefault();
      event.stopPropagation();
      router.go(paths.issue(issue()));
    },
  };
}

type Status = { readonly name: string; readonly style: { "--fill"?: number } };
type StatusKey = { readonly project: string; readonly status: string };
type Lookup = (issue: StatusKey) => Status | undefined;
const lookupKey: InjectionKey<Lookup> = Symbol("workflow-status");

export function provideStatuses(projects: Ref<readonly Project[]>): void {
  const byProject = computed(
    () =>
      new Map(
        projects.value.map(({ key, workflow: { statuses } }) => [
          key,
          new Map(
            statuses.map(({ key, name }) => [
              key,
              { name, style: fillStyle(statusFill(statuses, key)) },
            ]),
          ),
        ]),
      ),
  );
  provide(lookupKey, (issue) => byProject.value.get(issue.project)?.get(issue.status));
}

export function useStatuses() {
  const lookup = inject(lookupKey);
  if (lookup === undefined) {
    throw new Error("The workflow statuses were not provided");
  }
  return {
    fill: (issue: StatusKey) => lookup(issue)?.style ?? {},
    status: (issue: StatusKey) => lookup(issue)?.name ?? issue.status,
  };
}

export function fillStyle(fill: number | undefined): { "--fill"?: number } {
  return fill === undefined ? {} : { "--fill": fill };
}
