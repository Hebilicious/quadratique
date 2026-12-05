import type { IssueSummary } from "../board/model.ts";
import { statusFill } from "../board/view.ts";
import { paths } from "../route.ts";
import { useWorkspace } from "../workspace.ts";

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
      if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
        return;
      }
      event.preventDefault();
      event.stopPropagation();
      router.go(paths.issue(issue()));
    },
  };
}

/** The style that sets how much of an issue's status icon is filled (see `statusFill`). */
export function useStatusFill(): (issue: { project: string; status: string }) => {
  "--fill"?: number;
} {
  const { board } = useWorkspace();
  return (issue) => {
    const statuses = board
      .getSnapshot()
      .context.projects.find((project) => project.key === issue.project)?.workflow.statuses;
    return fillStyle(statuses === undefined ? undefined : statusFill(statuses, issue.status));
  };
}

export function fillStyle(fill: number | undefined): { "--fill"?: number } {
  return fill === undefined ? {} : { "--fill": fill };
}

export function useStatusName(): (issue: IssueSummary) => string {
  const { board } = useWorkspace();
  return (issue) =>
    board
      .getSnapshot()
      .context.projects.find((project) => project.key === issue.project)
      ?.workflow.statuses.find((status) => status.key === issue.status)?.name ?? issue.status;
}
