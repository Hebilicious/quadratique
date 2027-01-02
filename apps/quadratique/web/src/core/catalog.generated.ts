import * as app from "@acid-cat/core-effect/App";
import { Schema } from "effect";

type Path = readonly PropertyKey[];

type Issues = { readonly message: string; readonly path: Path }[];

function report(issues: Issues, path: Path, message: string): void {
  issues.push({ message, path });
}

function isJsonObject(value: unknown): value is { readonly [key: string]: unknown } {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function equalJson(left: unknown, right: unknown): boolean {
  if (Array.isArray(left)) {
    if (!Array.isArray(right) || left.length !== right.length) return false;
    for (let index = 0; index < left.length; index++) if (!equalJson(left[index], right[index])) return false;
    return true;
  }
  if (!isJsonObject(left)) return left === right;
  const prototype: unknown = Object.getPrototypeOf(left);
  if (!isJsonObject(right) || (prototype !== null && !(isJsonObject(prototype) && prototype.constructor === Object))) return false;
  const keys = Object.keys(left);
  return keys.length === Object.keys(right).length && keys.every((key) => Object.hasOwn(right, key) && equalJson(left[key], right[key]));
}

function equalsOneOf(value: unknown, values: readonly unknown[]): boolean {
  return values.some((each) => equalJson(value, each));
}

function checked<S extends Schema.Top>(schema: S, check: (value: unknown, path: Path, issues: Issues) => boolean) {
  const filter = Schema.makeFilter((value) => {
    const issues: Issues = [];
    check(value, [], issues);
    return issues.map(({ path, message }) => ({ path, issue: message }));
  });
  return Schema.declare(Schema.is(Schema.toEncoded(schema))).check(filter).pipe(Schema.decodeTo(schema.check(filter)));
}

export const $defs = {
  "Actor": {
    "description": "Who made a change: verified `principal` stamped by the server when authenticated, plus self-declared kind and agent metadata.",
    "properties": {
      "harness": {
        "description": "The coding agent, such as `claude-code` or `codex`.",
        "maxLength": 64,
        "pattern": "^[a-z][a-z0-9]*(-[a-z0-9]+)*$",
        "type": "string"
      },
      "host": {
        "description": "What runs the harness, such as `t3`.",
        "maxLength": 64,
        "pattern": "^[a-z][a-z0-9]*(-[a-z0-9]+)*$",
        "type": "string"
      },
      "hostThread": {
        "description": "The id of the host's thread or session that runs the agent.",
        "maxLength": 200,
        "minLength": 1,
        "type": "string"
      },
      "kind": {
        "enum": [
          "human",
          "agent"
        ],
        "type": "string"
      },
      "model": {
        "description": "The model of the agent.",
        "maxLength": 128,
        "minLength": 1,
        "type": "string"
      },
      "name": {
        "$ref": "#/$defs/ActorName"
      },
      "parent": {
        "$ref": "#/$defs/ActorName",
        "description": "The actor that started this one: the agent whose subagent this is, or that delegated the work."
      },
      "principal": {
        "$ref": "#/$defs/Principal"
      },
      "role": {
        "$ref": "#/$defs/Role"
      },
      "session": {
        "description": "The id of the harness's own session.",
        "maxLength": 200,
        "minLength": 1,
        "type": "string"
      }
    },
    "required": [
      "kind",
      "name"
    ],
    "type": "object"
  },
  "ActorName": {
    "description": "The name of an actor. An agent's is built from its members, `[<role>]<harness>(<host>)@<worktree directory name>`, each part absent when its member is and `agent` for an absent harness: `[security]claude-code(t3)@fix-login`, `claude-code@fix-login`; through `webmcp`, harness `browser` and no worktree: `browser`. The human's is the login name. The server's own changes are by the agent `quadratique`; a call with no actor is by the agent `agent`.",
    "maxLength": 420,
    "minLength": 1,
    "type": "string"
  },
  "AdminOnly": {
    "type": "object"
  },
  "AsOf": {
    "anyOf": [
      {
        "$ref": "#/$defs/Time"
      },
      {
        "$ref": "#/$defs/CommitHash"
      }
    ],
    "description": "Read the state as of a moment: a `Time` (the last database commit at or before it; before the first, an empty board), or a `CommitHash` (`UnknownCommit` when no single commit has it). Default: now.",
    "type": "string"
  },
  "Assignee": {
    "description": "Who must act on the issue: any human, a specific teammate (`user`), or any agent with one role. An issue assigned to someone is ready only for them; one assigned to nobody is ready for everyone. On an issue assigned to a human, an agent cannot claim it or change its status or its assignee.",
    "oneOf": [
      {
        "additionalProperties": false,
        "properties": {
          "kind": {
            "const": "human",
            "type": "string"
          },
          "user": {
            "description": "Optional teammate user id; absent means any human.",
            "maxLength": 128,
            "minLength": 1,
            "type": "string"
          }
        },
        "required": [
          "kind"
        ],
        "type": "object"
      },
      {
        "additionalProperties": false,
        "properties": {
          "kind": {
            "const": "agent",
            "type": "string"
          },
          "role": {
            "$ref": "#/$defs/Role"
          }
        },
        "required": [
          "kind",
          "role"
        ],
        "type": "object"
      }
    ]
  },
  "AuthSession": {
    "description": "An active hosted browser session belonging to the authenticated caller.",
    "properties": {
      "createdAt": {
        "$ref": "#/$defs/Time"
      },
      "current": {
        "description": "True when this session is the caller's current browser session.",
        "type": "boolean"
      },
      "expiresAt": {
        "$ref": "#/$defs/Time"
      },
      "id": {
        "$ref": "#/$defs/SessionId"
      },
      "lastSeenAt": {
        "$ref": "#/$defs/Time"
      },
      "userAgent": {
        "description": "User-Agent recorded when the session was created.",
        "maxLength": 512,
        "minLength": 1,
        "type": "string"
      }
    },
    "required": [
      "id",
      "createdAt",
      "expiresAt",
      "lastSeenAt",
      "current"
    ],
    "type": "object"
  },
  "BadCursor": {
    "type": "object"
  },
  "BaseNotMerged": {
    "properties": {
      "bases": {
        "description": "The issues it is stacked on that are not merged: not in the workflow's `merge` status or a later status, or in a status of the canceled category. A move into a canceled status is never refused.",
        "items": {
          "$ref": "#/$defs/IssueId"
        },
        "type": "array"
      },
      "issue": {
        "$ref": "#/$defs/IssueId"
      }
    },
    "required": [
      "issue",
      "bases"
    ],
    "type": "object"
  },
  "Category": {
    "description": "The kind of a status. An issue is resolved when its category is completed or canceled.",
    "enum": [
      "backlog",
      "unstarted",
      "started",
      "completed",
      "canceled"
    ],
    "type": "string"
  },
  "Change": {
    "description": "One change to one issue, or to one project, in one database commit. A commit that changes several issues gives one change for each, with the same `commit`.",
    "properties": {
      "at": {
        "format": "date-time",
        "type": "string"
      },
      "author": {
        "$ref": "#/$defs/Actor"
      },
      "branch": {
        "description": "The git branch of the author's working directory.",
        "type": "string"
      },
      "commit": {
        "$ref": "#/$defs/CommitHash"
      },
      "fields": {
        "items": {
          "$ref": "#/$defs/FieldChange"
        },
        "maxItems": 50,
        "type": "array"
      },
      "issue": {
        "$ref": "#/$defs/IssueId",
        "description": "The issue changed. Absent for a change to the project itself."
      },
      "operation": {
        "description": "Why the change was made: the capability, such as `issue.claim`, or the server's own work: `git.merged` when the ref watcher sees a merge.",
        "maxLength": 128,
        "type": "string"
      },
      "project": {
        "$ref": "#/$defs/ProjectKey"
      },
      "reason": {
        "description": "The free text of the input's `reason`, or the human's words that an agent gave (`humanWords`).",
        "maxLength": 500,
        "minLength": 1,
        "type": "string"
      },
      "worktree": {
        "description": "The author's worktree.",
        "maxLength": 4096,
        "minLength": 1,
        "type": "string"
      }
    },
    "required": [
      "commit",
      "at",
      "author",
      "operation",
      "project",
      "fields"
    ],
    "type": "object"
  },
  "ChangedIssue": {
    "properties": {
      "fields": {
        "description": "The names of the fields that changed.",
        "items": {
          "maxLength": 64,
          "minLength": 1,
          "type": "string"
        },
        "maxItems": 50,
        "type": "array"
      },
      "issue": {
        "$ref": "#/$defs/IssueSummary"
      }
    },
    "required": [
      "issue",
      "fields"
    ],
    "type": "object"
  },
  "Claim": {
    "description": "Who holds the issue, and where the work happens. Ownership matches `(principal, actor.kind, harness, session)` for sessioned agents, or `(principal, actor.kind, actor.name, machine, worktree)` as fallback. One holder per claim; acting from another worktree changes neither `branch`, `machine` nor `worktree`.",
    "properties": {
      "branch": {
        "description": "The git branch of the holder.",
        "type": "string"
      },
      "holder": {
        "$ref": "#/$defs/Actor"
      },
      "machine": {
        "description": "Stable id of the client machine that started the claim.",
        "maxLength": 128,
        "minLength": 1,
        "type": "string"
      },
      "since": {
        "format": "date-time",
        "type": "string"
      },
      "worktree": {
        "description": "The absolute path of the holder's worktree.",
        "maxLength": 4096,
        "minLength": 1,
        "type": "string"
      }
    },
    "required": [
      "holder",
      "branch",
      "worktree",
      "since"
    ],
    "type": "object"
  },
  "ClaimsHeld": {
    "properties": {
      "issues": {
        "description": "The issues of the project that hold a claim.",
        "items": {
          "$ref": "#/$defs/IssueId"
        },
        "type": "array"
      }
    },
    "required": [
      "issues"
    ],
    "type": "object"
  },
  "CommitHash": {
    "description": "A database commit, by its hash: whole, or its first 7 or more hex digits.",
    "pattern": "^[0-9a-f]{7,64}$",
    "type": "string"
  },
  "Cycle": {
    "properties": {
      "path": {
        "items": {
          "$ref": "#/$defs/IssueId"
        },
        "type": "array"
      }
    },
    "required": [
      "path"
    ],
    "type": "object"
  },
  "Date": {
    "description": "A day, such as `2030-01-15`.",
    "pattern": "^([0-9]{4}-((0[13578]|1[02])-(0[1-9]|[12][0-9]|3[01])|(0[469]|11)-(0[1-9]|[12][0-9]|30)|02-(0[1-9]|1[0-9]|2[0-8]))|([0-9]{2}(0[48]|[2468][048]|[13579][26])|([02468][048]|[13579][26])00)-02-29)$",
    "type": "string"
  },
  "Extra": {
    "additionalProperties": {
      "maxLength": 300,
      "minLength": 1,
      "type": "string"
    },
    "description": "Free fields, string to string.",
    "maxProperties": 16,
    "propertyNames": {
      "maxLength": 64,
      "pattern": "^[a-z][a-z0-9]*([._-][a-z0-9]+)*$"
    },
    "type": "object"
  },
  "FieldChange": {
    "description": "One field, before and after, each as JSON text; absent: no value. `field` is a member of the issue or of the project, such as `status` or `workflow`. An added note is `notes` with its text in `after` and no `before`.",
    "properties": {
      "after": {
        "type": "string"
      },
      "before": {
        "type": "string"
      },
      "field": {
        "maxLength": 64,
        "minLength": 1,
        "type": "string"
      }
    },
    "required": [
      "field"
    ],
    "type": "object"
  },
  "GitCommit": {
    "description": "A git commit, by its whole hash: 40 lowercase hexadecimal digits, or 64 in a SHA-256 repository.",
    "pattern": "^([0-9a-f]{40}|[0-9a-f]{64})$",
    "type": "string"
  },
  "Held": {
    "properties": {
      "claim": {
        "$ref": "#/$defs/Claim"
      },
      "issue": {
        "$ref": "#/$defs/IssueId"
      }
    },
    "required": [
      "issue",
      "claim"
    ],
    "type": "object"
  },
  "HumanOnly": {
    "type": "object"
  },
  "ImportedIssue": {
    "additionalProperties": false,
    "description": "One issue of an import. A member that it leaves out leaves that member of the issue as it is.",
    "properties": {
      "assignee": {
        "$ref": "#/$defs/Assignee"
      },
      "description": {
        "maxLength": 20000,
        "minLength": 1,
        "type": "string"
      },
      "key": {
        "$ref": "#/$defs/SourceKey"
      },
      "labels": {
        "description": "Replaces every label of the issue.",
        "items": {
          "$ref": "#/$defs/Label"
        },
        "maxItems": 20,
        "type": "array"
      },
      "links": {
        "description": "Replaces every link of the issue.",
        "items": {
          "$ref": "#/$defs/Link"
        },
        "maxItems": 50,
        "type": "array"
      },
      "priority": {
        "$ref": "#/$defs/Priority"
      },
      "relations": {
        "description": "Replaces every relation from this issue that an import made; a relation made by hand stays.",
        "items": {
          "$ref": "#/$defs/ImportedRelation"
        },
        "maxItems": 50,
        "type": "array"
      },
      "title": {
        "maxLength": 200,
        "minLength": 1,
        "type": "string"
      }
    },
    "required": [
      "key",
      "title"
    ],
    "type": "object"
  },
  "ImportedRelation": {
    "additionalProperties": false,
    "description": "`issue <kind> key`: a relation from the imported issue to the issue of another key of the same source, as `issue.link` makes it.",
    "properties": {
      "key": {
        "$ref": "#/$defs/SourceKey"
      },
      "kind": {
        "enum": [
          "blocks",
          "related",
          "duplicate"
        ],
        "type": "string"
      }
    },
    "required": [
      "kind",
      "key"
    ],
    "type": "object"
  },
  "InvalidRemote": {
    "properties": {
      "remote": {
        "maxLength": 512,
        "minLength": 1,
        "type": "string"
      }
    },
    "required": [
      "remote"
    ],
    "type": "object"
  },
  "Issue": {
    "properties": {
      "acceptance": {
        "description": "The acceptance criteria.",
        "maxLength": 20000,
        "minLength": 1,
        "type": "string"
      },
      "assignee": {
        "$ref": "#/$defs/Assignee"
      },
      "blockedBy": {
        "description": "The unresolved issues that keep this one from being ready: its blockers, its unresolved children, the blockers of its ancestors, and the issues it is stacked on that give it the reason `stacked`.",
        "items": {
          "$ref": "#/$defs/IssueId"
        },
        "type": "array"
      },
      "category": {
        "$ref": "#/$defs/Category"
      },
      "children": {
        "items": {
          "$ref": "#/$defs/IssueId"
        },
        "type": "array"
      },
      "claim": {
        "$ref": "#/$defs/Claim"
      },
      "createdAt": {
        "format": "date-time",
        "type": "string"
      },
      "createdBy": {
        "$ref": "#/$defs/Actor"
      },
      "description": {
        "maxLength": 20000,
        "minLength": 1,
        "type": "string"
      },
      "due": {
        "$ref": "#/$defs/Date"
      },
      "evidence": {
        "description": "What was checked, from `issue.finish`.",
        "maxLength": 20000,
        "minLength": 1,
        "type": "string"
      },
      "id": {
        "$ref": "#/$defs/IssueId"
      },
      "labels": {
        "items": {
          "$ref": "#/$defs/Label"
        },
        "maxItems": 20,
        "type": "array"
      },
      "links": {
        "description": "What the imported issue is about. Empty for an issue made by hand.",
        "items": {
          "$ref": "#/$defs/Link"
        },
        "maxItems": 50,
        "type": "array"
      },
      "milestone": {
        "maxLength": 64,
        "minLength": 1,
        "type": "string"
      },
      "notReady": {
        "description": "Why the issue is not ready; absent when it is.",
        "items": {
          "$ref": "#/$defs/NotReadyReason"
        },
        "maxItems": 7,
        "type": "array"
      },
      "notes": {
        "description": "The last 50 notes, oldest first. A note is never changed or removed; `history.query` with `issue` gives every note.",
        "items": {
          "$ref": "#/$defs/Note"
        },
        "maxItems": 50,
        "type": "array"
      },
      "order": {
        "description": "The position of the issue in lists and boards. Lower comes first.",
        "type": "number"
      },
      "parent": {
        "$ref": "#/$defs/IssueId"
      },
      "priority": {
        "$ref": "#/$defs/Priority"
      },
      "project": {
        "$ref": "#/$defs/ProjectKey"
      },
      "ready": {
        "description": "Computed, never stored. True when the category is unstarted, nobody holds a claim, every blocker and every child is resolved, no ancestor has an unresolved blocker, every issue it is stacked on is in review and the caller works from its branch, or is merged, and the issue is assigned to nobody or to the caller: the human, or the caller's role. A blocker that cannot be read counts as unresolved.",
        "type": "boolean"
      },
      "relations": {
        "items": {
          "$ref": "#/$defs/Relation"
        },
        "type": "array"
      },
      "revision": {
        "description": "Grows by one with each change to the issue's own fields, claims and status moves included; relations leave it. `issue.update` takes it.",
        "minimum": 1,
        "type": "integer"
      },
      "source": {
        "$ref": "#/$defs/Source"
      },
      "status": {
        "$ref": "#/$defs/Status"
      },
      "title": {
        "maxLength": 200,
        "minLength": 1,
        "type": "string"
      },
      "updatedAt": {
        "format": "date-time",
        "type": "string"
      },
      "work": {
        "$ref": "#/$defs/Work"
      }
    },
    "required": [
      "id",
      "project",
      "title",
      "status",
      "category",
      "priority",
      "labels",
      "ready",
      "blockedBy",
      "order",
      "revision",
      "updatedAt",
      "notes",
      "relations",
      "children",
      "createdAt",
      "createdBy",
      "links"
    ],
    "type": "object"
  },
  "IssueAnswer": {
    "description": "The answer about one issue: the issue, with its body, relations and children, under `issue`.",
    "properties": {
      "issue": {
        "$ref": "#/$defs/Issue"
      },
      "leftForHuman": {
        "const": true,
        "description": "The human's words came with `confidence` below `high`: the call applied none of its fields, its `notes` included; only a note of the words was added.",
        "type": "boolean"
      }
    },
    "required": [
      "issue"
    ],
    "type": "object"
  },
  "IssueId": {
    "description": "An issue, such as `ABC-12`. Derived from the project's renamable key and a server-assigned number; old keys of the project still resolve to the current issue id.",
    "maxLength": 20,
    "pattern": "^[A-Z][A-Z0-9]{1,9}-[1-9][0-9]{0,8}$",
    "type": "string"
  },
  "IssueIds": {
    "properties": {
      "count": {
        "minimum": 0,
        "type": "integer"
      },
      "issues": {
        "description": "The first 200, by id.",
        "items": {
          "$ref": "#/$defs/IssueId"
        },
        "maxItems": 200,
        "type": "array"
      }
    },
    "required": [
      "count",
      "issues"
    ],
    "type": "object"
  },
  "IssueSummary": {
    "properties": {
      "assignee": {
        "$ref": "#/$defs/Assignee"
      },
      "blockedBy": {
        "description": "The unresolved issues that keep this one from being ready: its blockers, its unresolved children, the blockers of its ancestors, and the issues it is stacked on that give it the reason `stacked`.",
        "items": {
          "$ref": "#/$defs/IssueId"
        },
        "type": "array"
      },
      "category": {
        "$ref": "#/$defs/Category"
      },
      "claim": {
        "$ref": "#/$defs/Claim"
      },
      "due": {
        "$ref": "#/$defs/Date"
      },
      "id": {
        "$ref": "#/$defs/IssueId"
      },
      "labels": {
        "items": {
          "$ref": "#/$defs/Label"
        },
        "maxItems": 20,
        "type": "array"
      },
      "milestone": {
        "maxLength": 64,
        "minLength": 1,
        "type": "string"
      },
      "notReady": {
        "description": "Why the issue is not ready; absent when it is.",
        "items": {
          "$ref": "#/$defs/NotReadyReason"
        },
        "maxItems": 7,
        "type": "array"
      },
      "order": {
        "description": "The position of the issue in lists and boards. Lower comes first.",
        "type": "number"
      },
      "parent": {
        "$ref": "#/$defs/IssueId"
      },
      "priority": {
        "$ref": "#/$defs/Priority"
      },
      "project": {
        "$ref": "#/$defs/ProjectKey"
      },
      "ready": {
        "description": "Computed, never stored. True when the category is unstarted, nobody holds a claim, every blocker and every child is resolved, no ancestor has an unresolved blocker, every issue it is stacked on is in review and the caller works from its branch, or is merged, and the issue is assigned to nobody or to the caller: the human, or the caller's role. A blocker that cannot be read counts as unresolved.",
        "type": "boolean"
      },
      "revision": {
        "description": "Grows by one with each change to the issue's own fields, claims and status moves included; relations leave it. `issue.update` takes it.",
        "minimum": 1,
        "type": "integer"
      },
      "status": {
        "$ref": "#/$defs/Status"
      },
      "title": {
        "maxLength": 200,
        "minLength": 1,
        "type": "string"
      },
      "updatedAt": {
        "format": "date-time",
        "type": "string"
      }
    },
    "required": [
      "id",
      "project",
      "title",
      "status",
      "category",
      "priority",
      "labels",
      "ready",
      "blockedBy",
      "order",
      "revision",
      "updatedAt"
    ],
    "type": "object"
  },
  "IssueSummaryAnswer": {
    "description": "The answer about one issue: its summary, under `issue`.",
    "properties": {
      "issue": {
        "$ref": "#/$defs/IssueSummary"
      },
      "leftForHuman": {
        "const": true,
        "description": "The human's words came with `confidence` below `high`: the call applied none of its fields, its `notes` included; only a note of the words was added.",
        "type": "boolean"
      }
    },
    "required": [
      "issue"
    ],
    "type": "object"
  },
  "KeyReserved": {
    "properties": {
      "project": {
        "$ref": "#/$defs/ProjectKey"
      }
    },
    "required": [
      "project"
    ],
    "type": "object"
  },
  "Label": {
    "maxLength": 48,
    "pattern": "^[a-z0-9]+([:._-][a-z0-9]+)*$",
    "type": "string"
  },
  "LandedCommit": {
    "additionalProperties": false,
    "properties": {
      "commit": {
        "$ref": "#/$defs/GitCommit"
      },
      "url": {
        "description": "Forge commit URL for `commit`.",
        "maxLength": 2048,
        "pattern": "^https://[a-z0-9-]+(\\.[a-z0-9-]+)+(:[0-9]{1,5})?/[^\\s@#?]+$",
        "type": "string"
      }
    },
    "required": [
      "commit"
    ],
    "type": "object"
  },
  "Link": {
    "additionalProperties": false,
    "description": "A reference: what the issue is about, such as a file (`file`), in a kind that the source names. It changes nothing else.",
    "properties": {
      "id": {
        "maxLength": 500,
        "minLength": 1,
        "type": "string"
      },
      "kind": {
        "maxLength": 32,
        "pattern": "^[a-z][a-z0-9]*(-[a-z0-9]+)*$",
        "type": "string"
      }
    },
    "required": [
      "kind",
      "id"
    ],
    "type": "object"
  },
  "MergedBeforeBase": {
    "properties": {
      "issues": {
        "description": "The issues that would be at the `merge` status or later while an issue they are stacked on is not merged.",
        "items": {
          "$ref": "#/$defs/IssueId"
        },
        "type": "array"
      }
    },
    "required": [
      "issues"
    ],
    "type": "object"
  },
  "Move": {
    "description": "A member of a workflow's `moves`.",
    "enum": [
      "claim",
      "review",
      "merge",
      "release",
      "checks"
    ],
    "type": "string"
  },
  "NameTaken": {
    "properties": {
      "view": {
        "$ref": "#/$defs/SavedViewId"
      }
    },
    "required": [
      "view"
    ],
    "type": "object"
  },
  "NoProject": {
    "type": "object"
  },
  "NoWorkingCopy": {
    "type": "object"
  },
  "NotClaimed": {
    "properties": {
      "issue": {
        "$ref": "#/$defs/IssueId"
      }
    },
    "required": [
      "issue"
    ],
    "type": "object"
  },
  "NotFound": {
    "properties": {
      "id": {
        "maxLength": 64,
        "minLength": 1,
        "type": "string"
      },
      "kind": {
        "enum": [
          "issue",
          "project",
          "view",
          "session",
          "notification"
        ],
        "type": "string"
      }
    },
    "required": [
      "kind",
      "id"
    ],
    "type": "object"
  },
  "NotReadyReason": {
    "description": "`category`: the status is not of the unstarted category. `blocked`: a blocker of the issue or of an ancestor is unresolved. `children`: a child is unresolved. `stacked`: the unresolved issue is stacked on an issue that is before the workflow's `review` status or canceled, or, when nobody holds it, on an issue in review whose branch the caller's branch does not contain. `assigned`: the issue is assigned, and not to the caller. `claimed`: someone else holds it. `mine`: the caller holds it, as `Claim` defines the holder.",
    "enum": [
      "category",
      "blocked",
      "children",
      "stacked",
      "assigned",
      "claimed",
      "mine"
    ],
    "type": "string"
  },
  "Note": {
    "description": "One note on an issue, for whoever comes next. Notes only grow: none is changed or removed.",
    "properties": {
      "at": {
        "format": "date-time",
        "type": "string"
      },
      "author": {
        "$ref": "#/$defs/ActorName"
      },
      "text": {
        "maxLength": 20000,
        "minLength": 1,
        "type": "string"
      }
    },
    "required": [
      "text",
      "author",
      "at"
    ],
    "type": "object"
  },
  "NotificationEvent": {
    "description": "High-signal commit event that can trigger an outgoing notification.",
    "enum": [
      "human_assigned",
      "decision_needed",
      "review_requested",
      "checks_failed"
    ],
    "type": "string"
  },
  "NotificationFormat": {
    "description": "Payload format for an outgoing notification sink: canonical JSON (`json`) or Discord embed (`discord`).",
    "enum": [
      "json",
      "discord"
    ],
    "type": "string"
  },
  "NotificationSink": {
    "description": "Redacted summary of a configured outgoing notification sink. Destination path, query, tokens, and signing secrets are write-only and never returned.",
    "properties": {
      "createdAt": {
        "$ref": "#/$defs/Time"
      },
      "createdBy": {
        "$ref": "#/$defs/ActorName"
      },
      "enabled": {
        "description": "False when delivery to this sink is paused.",
        "type": "boolean"
      },
      "events": {
        "description": "Events that trigger this sink.",
        "items": {
          "$ref": "#/$defs/NotificationEvent"
        },
        "maxItems": 4,
        "type": "array"
      },
      "format": {
        "$ref": "#/$defs/NotificationFormat"
      },
      "hasSecret": {
        "description": "True when an HMAC-SHA256 signing secret is configured.",
        "type": "boolean"
      },
      "id": {
        "$ref": "#/$defs/NotificationSinkId"
      },
      "name": {
        "$ref": "#/$defs/NotificationSinkName"
      },
      "project": {
        "$ref": "#/$defs/ProjectKey"
      },
      "updatedAt": {
        "$ref": "#/$defs/Time"
      },
      "updatedBy": {
        "$ref": "#/$defs/ActorName"
      },
      "urlHost": {
        "description": "HTTPS host of the configured destination URL (path and query redacted).",
        "maxLength": 255,
        "minLength": 1,
        "type": "string"
      }
    },
    "required": [
      "id",
      "name",
      "format",
      "urlHost",
      "hasSecret",
      "events",
      "enabled",
      "createdAt",
      "updatedAt"
    ],
    "type": "object"
  },
  "NotificationSinkId": {
    "description": "Stable server-assigned id of a notification sink, such as `snk_...`.",
    "maxLength": 64,
    "minLength": 1,
    "type": "string"
  },
  "NotificationSinkName": {
    "description": "Unique lowercase slug name of a notification sink, such as `ops-discord` or `ci-webhook`.",
    "maxLength": 64,
    "pattern": "^[a-z][a-z0-9]*(-[a-z0-9]+)*$",
    "type": "string"
  },
  "Principal": {
    "description": "Verified caller identity stamped by the server from authentication.",
    "properties": {
      "id": {
        "description": "Authenticated user id or service/workspace token id.",
        "maxLength": 128,
        "minLength": 1,
        "type": "string"
      },
      "kind": {
        "enum": [
          "user",
          "token"
        ],
        "type": "string"
      }
    },
    "required": [
      "kind",
      "id"
    ],
    "type": "object"
  },
  "Priority": {
    "description": "0 none, 1 urgent, 2 high, 3 medium, 4 low.",
    "maximum": 4,
    "minimum": 0,
    "type": "integer"
  },
  "Project": {
    "properties": {
      "defaultBranch": {
        "description": "The branch whose commits are merged work.",
        "type": "string"
      },
      "extra": {
        "$ref": "#/$defs/Extra"
      },
      "key": {
        "$ref": "#/$defs/ProjectKey"
      },
      "name": {
        "maxLength": 100,
        "minLength": 1,
        "type": "string"
      },
      "oldKeys": {
        "description": "Previous keys of this project that still resolve to it.",
        "items": {
          "$ref": "#/$defs/ProjectKey"
        },
        "type": "array"
      },
      "remote": {
        "$ref": "#/$defs/RemoteUrl"
      },
      "repository": {
        "description": "The absolute git common directory of the bound repository. Every worktree of it belongs to this project.",
        "maxLength": 4096,
        "minLength": 1,
        "type": "string"
      },
      "workflow": {
        "$ref": "#/$defs/Workflow"
      }
    },
    "required": [
      "key",
      "name",
      "workflow"
    ],
    "type": "object"
  },
  "ProjectKey": {
    "description": "The key of a project, the prefix of its issue ids, such as `ABC`.",
    "maxLength": 10,
    "pattern": "^[A-Z][A-Z0-9]{1,9}$",
    "type": "string"
  },
  "ProjectWriteResult": {
    "properties": {
      "defaultBranch": {
        "description": "The branch whose commits are merged work.",
        "type": "string"
      },
      "extra": {
        "$ref": "#/$defs/Extra"
      },
      "key": {
        "$ref": "#/$defs/ProjectKey"
      },
      "name": {
        "maxLength": 100,
        "minLength": 1,
        "type": "string"
      },
      "oldKeys": {
        "description": "Previous keys of this project that still resolve to it.",
        "items": {
          "$ref": "#/$defs/ProjectKey"
        },
        "type": "array"
      },
      "remote": {
        "$ref": "#/$defs/RemoteUrl"
      },
      "repository": {
        "description": "The absolute git common directory of the bound repository. Every worktree of it belongs to this project.",
        "maxLength": 4096,
        "minLength": 1,
        "type": "string"
      },
      "takenFrom": {
        "$ref": "#/$defs/ProjectKey",
        "description": "When `dangerously-take-key` took the key from another project, that project's current key."
      },
      "workflow": {
        "$ref": "#/$defs/Workflow"
      }
    },
    "required": [
      "key",
      "name",
      "workflow"
    ],
    "type": "object"
  },
  "Relation": {
    "properties": {
      "category": {
        "$ref": "#/$defs/Category"
      },
      "direction": {
        "description": "`outgoing`: this issue is A in `A <kind> B`. `incoming`: this issue is B.",
        "enum": [
          "outgoing",
          "incoming"
        ],
        "type": "string"
      },
      "issue": {
        "$ref": "#/$defs/IssueId"
      },
      "kind": {
        "$ref": "#/$defs/RelationKind"
      },
      "status": {
        "$ref": "#/$defs/Status"
      },
      "title": {
        "maxLength": 200,
        "minLength": 1,
        "type": "string"
      }
    },
    "required": [
      "kind",
      "direction",
      "issue",
      "title",
      "status",
      "category"
    ],
    "type": "object"
  },
  "RelationKind": {
    "description": "`A blocks B`: B is not ready while A is unresolved. `A duplicate B`: A tracks the same work as B. `A discovered-from B`: A was found while working on B. `A stacked-on B`: A's branch starts from B's branch; A is ready once B is in review, for a caller whose branch contains B's, or once B is merged, and A moves to the `merge` status only after B. Only `blocks` and `stacked-on` affect readiness.",
    "enum": [
      "blocks",
      "related",
      "duplicate",
      "discovered-from",
      "stacked-on"
    ],
    "type": "string"
  },
  "RemoteUrl": {
    "description": "Canonical HTTPS URL of a hosted Git repository (GitHub, GitLab including subgroups, Forgejo/Gitea, or Bitbucket), with credentials and `.git` stripped.",
    "maxLength": 512,
    "pattern": "^https://[a-z0-9-]+(\\.[a-z0-9-]+)+(:[0-9]{1,5})?/[A-Za-z0-9._-]+(/[A-Za-z0-9._-]+)+$",
    "type": "string"
  },
  "RepositoryBound": {
    "properties": {
      "project": {
        "$ref": "#/$defs/ProjectKey"
      }
    },
    "required": [
      "project"
    ],
    "type": "object"
  },
  "Resolved": {
    "properties": {
      "issue": {
        "$ref": "#/$defs/IssueId"
      },
      "status": {
        "$ref": "#/$defs/Status",
        "description": "The status of the canceled category that the issue is in."
      }
    },
    "required": [
      "issue",
      "status"
    ],
    "type": "object"
  },
  "Role": {
    "description": "A kind of work that agents are launched for, such as `security` or `web-design`. Several agents can have one role at once. An invalid `QUADRATIQUE_ROLE` makes the `quadratique` command fail before it calls the server.",
    "maxLength": 32,
    "pattern": "^[a-z][a-z0-9]*(-[a-z0-9]+)*$",
    "type": "string"
  },
  "SavedView": {
    "description": "A named filter of the web app. It belongs to the data folder, and so to the human.",
    "properties": {
      "filter": {
        "$ref": "#/$defs/SavedViewFilter"
      },
      "id": {
        "$ref": "#/$defs/SavedViewId"
      },
      "name": {
        "$ref": "#/$defs/SavedViewName"
      },
      "project": {
        "$ref": "#/$defs/ProjectKey",
        "description": "The project whose issues the view shows. Absent: every project."
      }
    },
    "required": [
      "id",
      "name",
      "filter"
    ],
    "type": "object"
  },
  "SavedViewFilter": {
    "description": "The filters of a saved view, as the query of the web app's address that shows them, such as `label=web&ready=true`. Empty for no filter. The server keeps it as it is given. The limit is about twice the longest query the web app's filters can make (4,265 characters: every list at its cap and a search of 200 four-byte characters, percent-encoded).",
    "maxLength": 8192,
    "type": "string"
  },
  "SavedViewId": {
    "description": "A saved view, such as `v3`. The server gives the id; it never changes and no other view of the data folder ever has it.",
    "maxLength": 20,
    "pattern": "^v[1-9][0-9]{0,8}$",
    "type": "string"
  },
  "SavedViewName": {
    "description": "The name of a saved view. The server keeps it without its leading and trailing spaces. Two views never have names that are the same once trimmed and lowercased.",
    "maxLength": 100,
    "minLength": 1,
    "pattern": "\\S",
    "type": "string"
  },
  "SavedViewRevision": {
    "description": "The revision of the list of saved views. It grows with each database commit that changes the list and never goes back: of two lists, the one with the higher revision is newer.",
    "minimum": 0,
    "type": "integer"
  },
  "SavedViews": {
    "description": "Every saved view, in the order the web app shows them, under `items`, at most 100: every write and every `view.changed` carries the whole list, and 100 views of the longest filter stay under 1 MiB.",
    "properties": {
      "items": {
        "items": {
          "$ref": "#/$defs/SavedView"
        },
        "maxItems": 100,
        "type": "array"
      },
      "revision": {
        "$ref": "#/$defs/SavedViewRevision"
      }
    },
    "required": [
      "revision",
      "items"
    ],
    "type": "object"
  },
  "SessionId": {
    "description": "Stable id of a hosted OAuth browser session.",
    "maxLength": 128,
    "minLength": 1,
    "type": "string"
  },
  "Source": {
    "additionalProperties": false,
    "description": "Where an imported issue comes from: its source and its key there; absent for an issue made by hand. The next complete import of the source finishes the issue when its key is gone.",
    "properties": {
      "key": {
        "maxLength": 200,
        "minLength": 1,
        "type": "string"
      },
      "name": {
        "maxLength": 32,
        "pattern": "^[a-z][a-z0-9]*(-[a-z0-9]+)*$",
        "type": "string"
      }
    },
    "required": [
      "name",
      "key"
    ],
    "type": "object"
  },
  "SourceKey": {
    "description": "The issue's key in its source, the same from import to import.",
    "maxLength": 200,
    "minLength": 1,
    "type": "string"
  },
  "SourceName": {
    "description": "The system that imported issues come from, such as `linter`, `scanner` or `errors`.",
    "maxLength": 32,
    "pattern": "^[a-z][a-z0-9]*(-[a-z0-9]+)*$",
    "type": "string"
  },
  "Status": {
    "description": "A status of the project's workflow, by its key, such as `in-review`. Rules read its category, its place in the workflow's `statuses` and the workflow's `moves`, never its key.",
    "maxLength": 32,
    "pattern": "^[a-z][a-z0-9]*(-[a-z0-9]+)*$",
    "type": "string"
  },
  "Time": {
    "description": "A moment in UTC, to the second, such as `2030-01-15T09:30:00Z`.",
    "pattern": "^([0-9]{4}-((0[13578]|1[02])-(0[1-9]|[12][0-9]|3[01])|(0[469]|11)-(0[1-9]|[12][0-9]|30)|02-(0[1-9]|1[0-9]|2[0-8]))|([0-9]{2}(0[48]|[2468][048]|[13579][26])|([02468][048]|[13579][26])00)-02-29)T([01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9]Z$",
    "type": "string"
  },
  "TooManyViews": {
    "properties": {
      "most": {
        "const": 100,
        "type": "integer"
      }
    },
    "required": [
      "most"
    ],
    "type": "object"
  },
  "UnknownCommit": {
    "properties": {
      "commit": {
        "pattern": "^[0-9a-f]{7,64}$",
        "type": "string"
      }
    },
    "required": [
      "commit"
    ],
    "type": "object"
  },
  "UnknownStatus": {
    "properties": {
      "status": {
        "$ref": "#/$defs/Status"
      },
      "statuses": {
        "description": "The statuses of the project's workflow.",
        "items": {
          "$ref": "#/$defs/Status"
        },
        "maxItems": 20,
        "type": "array"
      }
    },
    "required": [
      "status",
      "statuses"
    ],
    "type": "object"
  },
  "Work": {
    "additionalProperties": false,
    "description": "Where the issue's work is in git, read from the project's repository or canonical remote: only `issue.get` gives it, and only for an issue with a branch or a landed commit. Links are built from normalized GitHub, GitLab, Forgejo/Gitea, or Bitbucket remotes without contacting the forge.",
    "properties": {
      "branch": {
        "description": "The branch of the issue's claim, or of its last claim once the claim has ended; else the branch that landed it.",
        "type": "string"
      },
      "commits": {
        "description": "The commits on the default branch that landed the issue: a branch's tip, or a commit whose `Refs` trailer names it.",
        "items": {
          "$ref": "#/$defs/LandedCommit"
        },
        "type": "array"
      },
      "pullRequest": {
        "description": "Forge pull/merge request URL for `branch`. Absent when the branch is the default branch or no supported remote is bound.",
        "maxLength": 2048,
        "pattern": "^https://[a-z0-9-]+(\\.[a-z0-9-]+)+(:[0-9]{1,5})?/[^\\s@#?]+$",
        "type": "string"
      }
    },
    "required": [
      "commits"
    ],
    "type": "object"
  },
  "Workflow": {
    "additionalProperties": false,
    "default": {
      "moves": {
        "checks": "done",
        "claim": "in-progress",
        "merge": "merged",
        "release": "todo",
        "review": "in-review"
      },
      "statuses": [
        {
          "category": "backlog",
          "key": "backlog",
          "name": "Backlog"
        },
        {
          "category": "unstarted",
          "key": "todo",
          "name": "Todo"
        },
        {
          "category": "started",
          "key": "in-progress",
          "name": "In progress"
        },
        {
          "category": "started",
          "key": "in-review",
          "name": "In review"
        },
        {
          "category": "started",
          "key": "merged",
          "name": "Merged"
        },
        {
          "category": "completed",
          "key": "done",
          "name": "Done"
        },
        {
          "category": "canceled",
          "key": "canceled",
          "name": "Canceled"
        }
      ]
    },
    "description": "A project's statuses, and the status that each move of the server puts an issue in. Each key is once in `statuses` (`DuplicateStatus` otherwise). Each move names a status of the workflow, of the category it requires, the `merge` status is neither the `claim` nor the `review` status, and the `checks` status comes after the `merge` status, which it needs (`InvalidMove` otherwise). `project.create` gives the default.",
    "properties": {
      "moves": {
        "additionalProperties": false,
        "properties": {
          "checks": {
            "$ref": "#/$defs/Status",
            "description": "A status of the category backlog, unstarted, started or completed. Optional. Used by the ref watcher: every check of the commit that landed the issue on the default branch passed; a commit with a `.github/workflows/*.{yml,yaml}` workflow that triggers on `push` (or cannot be parsed) waits for a run of GitHub Actions, and one without such a workflow and without checks passes. A status after the `merge` status, so it needs a `merge` move. Without it, an issue stays in the `merge` status until someone moves it."
          },
          "claim": {
            "$ref": "#/$defs/Status",
            "description": "A status of the category started. Used by `issue.claim`."
          },
          "merge": {
            "$ref": "#/$defs/Status",
            "description": "A status of the category started or completed. Optional. Used by `issue.finish` and the ref watcher: the work is in the default branch. Completed when the project has no step after the merge. Leave it out for a project with no git repository: `issue.finish` then moves to the first completed status where it would move to this one, the ref watcher moves nothing, `issue.advance` fails with `NotAfterMerge`, and an issue counts as merged from the first completed status on."
          },
          "release": {
            "$ref": "#/$defs/Status",
            "description": "A status of the category unstarted. Used by `issue.release`."
          },
          "review": {
            "$ref": "#/$defs/Status",
            "description": "A status of the category started. Used by `issue.finish`: the work is finished and waits for its merge."
          }
        },
        "required": [
          "claim",
          "review",
          "release"
        ],
        "type": "object"
      },
      "statuses": {
        "description": "In board order, each key once.",
        "items": {
          "$ref": "#/$defs/WorkflowStatus"
        },
        "maxItems": 20,
        "minItems": 3,
        "type": "array"
      }
    },
    "required": [
      "statuses",
      "moves"
    ],
    "type": "object"
  },
  "WorkflowStatus": {
    "additionalProperties": false,
    "properties": {
      "category": {
        "$ref": "#/$defs/Category"
      },
      "key": {
        "$ref": "#/$defs/Status"
      },
      "name": {
        "description": "The name that people read, such as `In review`.",
        "maxLength": 32,
        "minLength": 1,
        "type": "string"
      }
    },
    "required": [
      "key",
      "name",
      "category"
    ],
    "type": "object"
  }
} as const;

function checkAssignee(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  let matched1 = 0;
  {
    const issues2: Issues = [];
    if (!isJsonObject(value)) report(issues2, path, "must be an object");
    if (isJsonObject(value)) {
      if (!Object.hasOwn(value, "kind")) report(issues2, path, "must have the property \"kind\"");
      if (Object.hasOwn(value, "kind")) {
        const value3 = value["kind"];
        if (!(typeof value3 === "string")) report(issues2, [...path, "kind"], "must be a string");
        if (!equalsOneOf(value3, ["human"])) report(issues2, [...path, "kind"], "must be \"human\"");
      }
      if (Object.hasOwn(value, "user")) {
        const value4 = value["user"];
        if (!(typeof value4 === "string")) report(issues2, [...path, "user"], "must be a string");
        if (typeof value4 === "string") {
          if (Array.from(value4).length < 1) report(issues2, [...path, "user"], "must have at least 1 characters");
          if (Array.from(value4).length > 128) report(issues2, [...path, "user"], "must have at most 128 characters");
        }
      }
      for (const key5 of Object.keys(value)) {
        if (!(["kind","user"].includes(key5))) {
          report(issues2, [...path, key5], "must not be present");
        }
      }
    }
    if (issues2.length === 0) matched1 += 1;
  }
  {
    const issues7: Issues = [];
    if (!isJsonObject(value)) report(issues7, path, "must be an object");
    if (isJsonObject(value)) {
      if (!Object.hasOwn(value, "kind")) report(issues7, path, "must have the property \"kind\"");
      if (!Object.hasOwn(value, "role")) report(issues7, path, "must have the property \"role\"");
      if (Object.hasOwn(value, "kind")) {
        const value8 = value["kind"];
        if (!(typeof value8 === "string")) report(issues7, [...path, "kind"], "must be a string");
        if (!equalsOneOf(value8, ["agent"])) report(issues7, [...path, "kind"], "must be \"agent\"");
      }
      if (Object.hasOwn(value, "role")) {
        const value9 = value["role"];
        checkRole(value9, [...path, "role"], issues7);
      }
      for (const key10 of Object.keys(value)) {
        if (!(["kind","role"].includes(key10))) {
          report(issues7, [...path, key10], "must not be present");
        }
      }
    }
    if (issues7.length === 0) matched1 += 1;
  }
  if (matched1 !== 1) report(issues, path, "must match exactly one schema of oneOf");
  return issues.length === count;
}

function checkRole(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!(typeof value === "string")) report(issues, path, "must be a string");
  if (typeof value === "string") {
    if (Array.from(value).length > 32) report(issues, path, "must have at most 32 characters");
    if (!new RegExp("^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "u").test(value)) report(issues, path, "must match the pattern ^[a-z][a-z0-9]*(-[a-z0-9]+)*$");
  }
  return issues.length === count;
}

function checkChangedIssue(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "issue")) report(issues, path, "must have the property \"issue\"");
    if (!Object.hasOwn(value, "fields")) report(issues, path, "must have the property \"fields\"");
    if (Object.hasOwn(value, "fields")) {
      const value1 = value["fields"];
      if (!Array.isArray(value1)) report(issues, [...path, "fields"], "must be an array");
      if (Array.isArray(value1)) {
        if (value1.length > 50) report(issues, [...path, "fields"], "must have at most 50 items");
        for (const [index2, item3] of value1.entries()) {
          if (!(typeof item3 === "string")) report(issues, [...path, "fields", index2], "must be a string");
          if (typeof item3 === "string") {
            if (Array.from(item3).length < 1) report(issues, [...path, "fields", index2], "must have at least 1 characters");
            if (Array.from(item3).length > 64) report(issues, [...path, "fields", index2], "must have at most 64 characters");
          }
        }
      }
    }
    if (Object.hasOwn(value, "issue")) {
      const value4 = value["issue"];
      checkIssueSummary(value4, [...path, "issue"], issues);
    }
  }
  return issues.length === count;
}

function checkIssueSummary(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "id")) report(issues, path, "must have the property \"id\"");
    if (!Object.hasOwn(value, "project")) report(issues, path, "must have the property \"project\"");
    if (!Object.hasOwn(value, "title")) report(issues, path, "must have the property \"title\"");
    if (!Object.hasOwn(value, "status")) report(issues, path, "must have the property \"status\"");
    if (!Object.hasOwn(value, "category")) report(issues, path, "must have the property \"category\"");
    if (!Object.hasOwn(value, "priority")) report(issues, path, "must have the property \"priority\"");
    if (!Object.hasOwn(value, "labels")) report(issues, path, "must have the property \"labels\"");
    if (!Object.hasOwn(value, "ready")) report(issues, path, "must have the property \"ready\"");
    if (!Object.hasOwn(value, "blockedBy")) report(issues, path, "must have the property \"blockedBy\"");
    if (!Object.hasOwn(value, "order")) report(issues, path, "must have the property \"order\"");
    if (!Object.hasOwn(value, "revision")) report(issues, path, "must have the property \"revision\"");
    if (!Object.hasOwn(value, "updatedAt")) report(issues, path, "must have the property \"updatedAt\"");
    if (Object.hasOwn(value, "assignee")) {
      const value1 = value["assignee"];
      checkAssignee(value1, [...path, "assignee"], issues);
    }
    if (Object.hasOwn(value, "blockedBy")) {
      const value2 = value["blockedBy"];
      if (!Array.isArray(value2)) report(issues, [...path, "blockedBy"], "must be an array");
      if (Array.isArray(value2)) {
        for (const [index3, item4] of value2.entries()) {
          checkIssueId(item4, [...path, "blockedBy", index3], issues);
        }
      }
    }
    if (Object.hasOwn(value, "category")) {
      const value5 = value["category"];
      checkCategory(value5, [...path, "category"], issues);
    }
    if (Object.hasOwn(value, "claim")) {
      const value6 = value["claim"];
      checkClaim(value6, [...path, "claim"], issues);
    }
    if (Object.hasOwn(value, "due")) {
      const value7 = value["due"];
      checkDate(value7, [...path, "due"], issues);
    }
    if (Object.hasOwn(value, "id")) {
      const value8 = value["id"];
      checkIssueId(value8, [...path, "id"], issues);
    }
    if (Object.hasOwn(value, "labels")) {
      const value9 = value["labels"];
      if (!Array.isArray(value9)) report(issues, [...path, "labels"], "must be an array");
      if (Array.isArray(value9)) {
        if (value9.length > 20) report(issues, [...path, "labels"], "must have at most 20 items");
        for (const [index10, item11] of value9.entries()) {
          checkLabel(item11, [...path, "labels", index10], issues);
        }
      }
    }
    if (Object.hasOwn(value, "milestone")) {
      const value12 = value["milestone"];
      if (!(typeof value12 === "string")) report(issues, [...path, "milestone"], "must be a string");
      if (typeof value12 === "string") {
        if (Array.from(value12).length < 1) report(issues, [...path, "milestone"], "must have at least 1 characters");
        if (Array.from(value12).length > 64) report(issues, [...path, "milestone"], "must have at most 64 characters");
      }
    }
    if (Object.hasOwn(value, "notReady")) {
      const value13 = value["notReady"];
      if (!Array.isArray(value13)) report(issues, [...path, "notReady"], "must be an array");
      if (Array.isArray(value13)) {
        if (value13.length > 7) report(issues, [...path, "notReady"], "must have at most 7 items");
        for (const [index14, item15] of value13.entries()) {
          checkNotReadyReason(item15, [...path, "notReady", index14], issues);
        }
      }
    }
    if (Object.hasOwn(value, "order")) {
      const value16 = value["order"];
      if (!Number.isFinite(value16)) report(issues, [...path, "order"], "must be a number");
    }
    if (Object.hasOwn(value, "parent")) {
      const value17 = value["parent"];
      checkIssueId(value17, [...path, "parent"], issues);
    }
    if (Object.hasOwn(value, "priority")) {
      const value18 = value["priority"];
      checkPriority(value18, [...path, "priority"], issues);
    }
    if (Object.hasOwn(value, "project")) {
      const value19 = value["project"];
      checkProjectKey(value19, [...path, "project"], issues);
    }
    if (Object.hasOwn(value, "ready")) {
      const value20 = value["ready"];
      if (!(typeof value20 === "boolean")) report(issues, [...path, "ready"], "must be a boolean");
    }
    if (Object.hasOwn(value, "revision")) {
      const value21 = value["revision"];
      if (!Number.isInteger(value21)) report(issues, [...path, "revision"], "must be an integer");
      if (typeof value21 === "number") {
        if (value21 < 1) report(issues, [...path, "revision"], "must be at least 1");
      }
    }
    if (Object.hasOwn(value, "status")) {
      const value22 = value["status"];
      checkStatus(value22, [...path, "status"], issues);
    }
    if (Object.hasOwn(value, "title")) {
      const value23 = value["title"];
      if (!(typeof value23 === "string")) report(issues, [...path, "title"], "must be a string");
      if (typeof value23 === "string") {
        if (Array.from(value23).length < 1) report(issues, [...path, "title"], "must have at least 1 characters");
        if (Array.from(value23).length > 200) report(issues, [...path, "title"], "must have at most 200 characters");
      }
    }
    if (Object.hasOwn(value, "updatedAt")) {
      const value24 = value["updatedAt"];
      if (!(typeof value24 === "string")) report(issues, [...path, "updatedAt"], "must be a string");
    }
  }
  return issues.length === count;
}

function checkIssueId(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!(typeof value === "string")) report(issues, path, "must be a string");
  if (typeof value === "string") {
    if (Array.from(value).length > 20) report(issues, path, "must have at most 20 characters");
    if (!new RegExp("^[A-Z][A-Z0-9]{1,9}-[1-9][0-9]{0,8}$", "u").test(value)) report(issues, path, "must match the pattern ^[A-Z][A-Z0-9]{1,9}-[1-9][0-9]{0,8}$");
  }
  return issues.length === count;
}

function checkCategory(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!(typeof value === "string")) report(issues, path, "must be a string");
  if (!equalsOneOf(value, ["backlog","unstarted","started","completed","canceled"])) report(issues, path, "must be one of \"backlog\", \"unstarted\", \"started\", \"completed\", \"canceled\"");
  return issues.length === count;
}

function checkClaim(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "holder")) report(issues, path, "must have the property \"holder\"");
    if (!Object.hasOwn(value, "branch")) report(issues, path, "must have the property \"branch\"");
    if (!Object.hasOwn(value, "worktree")) report(issues, path, "must have the property \"worktree\"");
    if (!Object.hasOwn(value, "since")) report(issues, path, "must have the property \"since\"");
    if (Object.hasOwn(value, "branch")) {
      const value1 = value["branch"];
      if (!(typeof value1 === "string")) report(issues, [...path, "branch"], "must be a string");
    }
    if (Object.hasOwn(value, "holder")) {
      const value2 = value["holder"];
      checkActor(value2, [...path, "holder"], issues);
    }
    if (Object.hasOwn(value, "machine")) {
      const value3 = value["machine"];
      if (!(typeof value3 === "string")) report(issues, [...path, "machine"], "must be a string");
      if (typeof value3 === "string") {
        if (Array.from(value3).length < 1) report(issues, [...path, "machine"], "must have at least 1 characters");
        if (Array.from(value3).length > 128) report(issues, [...path, "machine"], "must have at most 128 characters");
      }
    }
    if (Object.hasOwn(value, "since")) {
      const value4 = value["since"];
      if (!(typeof value4 === "string")) report(issues, [...path, "since"], "must be a string");
    }
    if (Object.hasOwn(value, "worktree")) {
      const value5 = value["worktree"];
      if (!(typeof value5 === "string")) report(issues, [...path, "worktree"], "must be a string");
      if (typeof value5 === "string") {
        if (Array.from(value5).length < 1) report(issues, [...path, "worktree"], "must have at least 1 characters");
        if (Array.from(value5).length > 4096) report(issues, [...path, "worktree"], "must have at most 4096 characters");
      }
    }
  }
  return issues.length === count;
}

function checkActor(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "kind")) report(issues, path, "must have the property \"kind\"");
    if (!Object.hasOwn(value, "name")) report(issues, path, "must have the property \"name\"");
    if (Object.hasOwn(value, "harness")) {
      const value1 = value["harness"];
      if (!(typeof value1 === "string")) report(issues, [...path, "harness"], "must be a string");
      if (typeof value1 === "string") {
        if (Array.from(value1).length > 64) report(issues, [...path, "harness"], "must have at most 64 characters");
        if (!new RegExp("^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "u").test(value1)) report(issues, [...path, "harness"], "must match the pattern ^[a-z][a-z0-9]*(-[a-z0-9]+)*$");
      }
    }
    if (Object.hasOwn(value, "host")) {
      const value2 = value["host"];
      if (!(typeof value2 === "string")) report(issues, [...path, "host"], "must be a string");
      if (typeof value2 === "string") {
        if (Array.from(value2).length > 64) report(issues, [...path, "host"], "must have at most 64 characters");
        if (!new RegExp("^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "u").test(value2)) report(issues, [...path, "host"], "must match the pattern ^[a-z][a-z0-9]*(-[a-z0-9]+)*$");
      }
    }
    if (Object.hasOwn(value, "hostThread")) {
      const value3 = value["hostThread"];
      if (!(typeof value3 === "string")) report(issues, [...path, "hostThread"], "must be a string");
      if (typeof value3 === "string") {
        if (Array.from(value3).length < 1) report(issues, [...path, "hostThread"], "must have at least 1 characters");
        if (Array.from(value3).length > 200) report(issues, [...path, "hostThread"], "must have at most 200 characters");
      }
    }
    if (Object.hasOwn(value, "kind")) {
      const value4 = value["kind"];
      if (!(typeof value4 === "string")) report(issues, [...path, "kind"], "must be a string");
      if (!equalsOneOf(value4, ["human","agent"])) report(issues, [...path, "kind"], "must be one of \"human\", \"agent\"");
    }
    if (Object.hasOwn(value, "model")) {
      const value5 = value["model"];
      if (!(typeof value5 === "string")) report(issues, [...path, "model"], "must be a string");
      if (typeof value5 === "string") {
        if (Array.from(value5).length < 1) report(issues, [...path, "model"], "must have at least 1 characters");
        if (Array.from(value5).length > 128) report(issues, [...path, "model"], "must have at most 128 characters");
      }
    }
    if (Object.hasOwn(value, "name")) {
      const value6 = value["name"];
      checkActorName(value6, [...path, "name"], issues);
    }
    if (Object.hasOwn(value, "parent")) {
      const value7 = value["parent"];
      checkActorName(value7, [...path, "parent"], issues);
    }
    if (Object.hasOwn(value, "principal")) {
      const value8 = value["principal"];
      checkPrincipal(value8, [...path, "principal"], issues);
    }
    if (Object.hasOwn(value, "role")) {
      const value9 = value["role"];
      checkRole(value9, [...path, "role"], issues);
    }
    if (Object.hasOwn(value, "session")) {
      const value10 = value["session"];
      if (!(typeof value10 === "string")) report(issues, [...path, "session"], "must be a string");
      if (typeof value10 === "string") {
        if (Array.from(value10).length < 1) report(issues, [...path, "session"], "must have at least 1 characters");
        if (Array.from(value10).length > 200) report(issues, [...path, "session"], "must have at most 200 characters");
      }
    }
  }
  return issues.length === count;
}

function checkActorName(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!(typeof value === "string")) report(issues, path, "must be a string");
  if (typeof value === "string") {
    if (Array.from(value).length < 1) report(issues, path, "must have at least 1 characters");
    if (Array.from(value).length > 420) report(issues, path, "must have at most 420 characters");
  }
  return issues.length === count;
}

function checkPrincipal(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "kind")) report(issues, path, "must have the property \"kind\"");
    if (!Object.hasOwn(value, "id")) report(issues, path, "must have the property \"id\"");
    if (Object.hasOwn(value, "id")) {
      const value1 = value["id"];
      if (!(typeof value1 === "string")) report(issues, [...path, "id"], "must be a string");
      if (typeof value1 === "string") {
        if (Array.from(value1).length < 1) report(issues, [...path, "id"], "must have at least 1 characters");
        if (Array.from(value1).length > 128) report(issues, [...path, "id"], "must have at most 128 characters");
      }
    }
    if (Object.hasOwn(value, "kind")) {
      const value2 = value["kind"];
      if (!(typeof value2 === "string")) report(issues, [...path, "kind"], "must be a string");
      if (!equalsOneOf(value2, ["user","token"])) report(issues, [...path, "kind"], "must be one of \"user\", \"token\"");
    }
  }
  return issues.length === count;
}

function checkDate(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!(typeof value === "string")) report(issues, path, "must be a string");
  if (typeof value === "string") {
    if (!new RegExp("^([0-9]{4}-((0[13578]|1[02])-(0[1-9]|[12][0-9]|3[01])|(0[469]|11)-(0[1-9]|[12][0-9]|30)|02-(0[1-9]|1[0-9]|2[0-8]))|([0-9]{2}(0[48]|[2468][048]|[13579][26])|([02468][048]|[13579][26])00)-02-29)$", "u").test(value)) report(issues, path, "must match the pattern ^([0-9]{4}-((0[13578]|1[02])-(0[1-9]|[12][0-9]|3[01])|(0[469]|11)-(0[1-9]|[12][0-9]|30)|02-(0[1-9]|1[0-9]|2[0-8]))|([0-9]{2}(0[48]|[2468][048]|[13579][26])|([02468][048]|[13579][26])00)-02-29)$");
  }
  return issues.length === count;
}

function checkLabel(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!(typeof value === "string")) report(issues, path, "must be a string");
  if (typeof value === "string") {
    if (Array.from(value).length > 48) report(issues, path, "must have at most 48 characters");
    if (!new RegExp("^[a-z0-9]+([:._-][a-z0-9]+)*$", "u").test(value)) report(issues, path, "must match the pattern ^[a-z0-9]+([:._-][a-z0-9]+)*$");
  }
  return issues.length === count;
}

function checkNotReadyReason(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!(typeof value === "string")) report(issues, path, "must be a string");
  if (!equalsOneOf(value, ["category","blocked","children","stacked","assigned","claimed","mine"])) report(issues, path, "must be one of \"category\", \"blocked\", \"children\", \"stacked\", \"assigned\", \"claimed\", \"mine\"");
  return issues.length === count;
}

function checkPriority(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!Number.isInteger(value)) report(issues, path, "must be an integer");
  if (typeof value === "number") {
    if (value < 0) report(issues, path, "must be at least 0");
    if (value > 4) report(issues, path, "must be at most 4");
  }
  return issues.length === count;
}

function checkProjectKey(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!(typeof value === "string")) report(issues, path, "must be a string");
  if (typeof value === "string") {
    if (Array.from(value).length > 10) report(issues, path, "must have at most 10 characters");
    if (!new RegExp("^[A-Z][A-Z0-9]{1,9}$", "u").test(value)) report(issues, path, "must match the pattern ^[A-Z][A-Z0-9]{1,9}$");
  }
  return issues.length === count;
}

function checkStatus(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!(typeof value === "string")) report(issues, path, "must be a string");
  if (typeof value === "string") {
    if (Array.from(value).length > 32) report(issues, path, "must have at most 32 characters");
    if (!new RegExp("^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "u").test(value)) report(issues, path, "must match the pattern ^[a-z][a-z0-9]*(-[a-z0-9]+)*$");
  }
  return issues.length === count;
}

function checkImportedIssue(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "key")) report(issues, path, "must have the property \"key\"");
    if (!Object.hasOwn(value, "title")) report(issues, path, "must have the property \"title\"");
    if (Object.hasOwn(value, "assignee")) {
      const value1 = value["assignee"];
      checkAssignee(value1, [...path, "assignee"], issues);
    }
    if (Object.hasOwn(value, "description")) {
      const value2 = value["description"];
      if (!(typeof value2 === "string")) report(issues, [...path, "description"], "must be a string");
      if (typeof value2 === "string") {
        if (Array.from(value2).length < 1) report(issues, [...path, "description"], "must have at least 1 characters");
        if (Array.from(value2).length > 20000) report(issues, [...path, "description"], "must have at most 20000 characters");
      }
    }
    if (Object.hasOwn(value, "key")) {
      const value3 = value["key"];
      checkSourceKey(value3, [...path, "key"], issues);
    }
    if (Object.hasOwn(value, "labels")) {
      const value4 = value["labels"];
      if (!Array.isArray(value4)) report(issues, [...path, "labels"], "must be an array");
      if (Array.isArray(value4)) {
        if (value4.length > 20) report(issues, [...path, "labels"], "must have at most 20 items");
        for (const [index5, item6] of value4.entries()) {
          checkLabel(item6, [...path, "labels", index5], issues);
        }
      }
    }
    if (Object.hasOwn(value, "links")) {
      const value7 = value["links"];
      if (!Array.isArray(value7)) report(issues, [...path, "links"], "must be an array");
      if (Array.isArray(value7)) {
        if (value7.length > 50) report(issues, [...path, "links"], "must have at most 50 items");
        for (const [index8, item9] of value7.entries()) {
          checkLink(item9, [...path, "links", index8], issues);
        }
      }
    }
    if (Object.hasOwn(value, "priority")) {
      const value10 = value["priority"];
      checkPriority(value10, [...path, "priority"], issues);
    }
    if (Object.hasOwn(value, "relations")) {
      const value11 = value["relations"];
      if (!Array.isArray(value11)) report(issues, [...path, "relations"], "must be an array");
      if (Array.isArray(value11)) {
        if (value11.length > 50) report(issues, [...path, "relations"], "must have at most 50 items");
        for (const [index12, item13] of value11.entries()) {
          checkImportedRelation(item13, [...path, "relations", index12], issues);
        }
      }
    }
    if (Object.hasOwn(value, "title")) {
      const value14 = value["title"];
      if (!(typeof value14 === "string")) report(issues, [...path, "title"], "must be a string");
      if (typeof value14 === "string") {
        if (Array.from(value14).length < 1) report(issues, [...path, "title"], "must have at least 1 characters");
        if (Array.from(value14).length > 200) report(issues, [...path, "title"], "must have at most 200 characters");
      }
    }
    for (const key15 of Object.keys(value)) {
      if (!(["assignee","description","key","labels","links","priority","relations","title"].includes(key15))) {
        report(issues, [...path, key15], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkSourceKey(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!(typeof value === "string")) report(issues, path, "must be a string");
  if (typeof value === "string") {
    if (Array.from(value).length < 1) report(issues, path, "must have at least 1 characters");
    if (Array.from(value).length > 200) report(issues, path, "must have at most 200 characters");
  }
  return issues.length === count;
}

function checkLink(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "kind")) report(issues, path, "must have the property \"kind\"");
    if (!Object.hasOwn(value, "id")) report(issues, path, "must have the property \"id\"");
    if (Object.hasOwn(value, "id")) {
      const value1 = value["id"];
      if (!(typeof value1 === "string")) report(issues, [...path, "id"], "must be a string");
      if (typeof value1 === "string") {
        if (Array.from(value1).length < 1) report(issues, [...path, "id"], "must have at least 1 characters");
        if (Array.from(value1).length > 500) report(issues, [...path, "id"], "must have at most 500 characters");
      }
    }
    if (Object.hasOwn(value, "kind")) {
      const value2 = value["kind"];
      if (!(typeof value2 === "string")) report(issues, [...path, "kind"], "must be a string");
      if (typeof value2 === "string") {
        if (Array.from(value2).length > 32) report(issues, [...path, "kind"], "must have at most 32 characters");
        if (!new RegExp("^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "u").test(value2)) report(issues, [...path, "kind"], "must match the pattern ^[a-z][a-z0-9]*(-[a-z0-9]+)*$");
      }
    }
    for (const key3 of Object.keys(value)) {
      if (!(["id","kind"].includes(key3))) {
        report(issues, [...path, key3], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkImportedRelation(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "kind")) report(issues, path, "must have the property \"kind\"");
    if (!Object.hasOwn(value, "key")) report(issues, path, "must have the property \"key\"");
    if (Object.hasOwn(value, "key")) {
      const value1 = value["key"];
      checkSourceKey(value1, [...path, "key"], issues);
    }
    if (Object.hasOwn(value, "kind")) {
      const value2 = value["kind"];
      if (!(typeof value2 === "string")) report(issues, [...path, "kind"], "must be a string");
      if (!equalsOneOf(value2, ["blocks","related","duplicate"])) report(issues, [...path, "kind"], "must be one of \"blocks\", \"related\", \"duplicate\"");
    }
    for (const key3 of Object.keys(value)) {
      if (!(["key","kind"].includes(key3))) {
        report(issues, [...path, key3], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkIssue(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "id")) report(issues, path, "must have the property \"id\"");
    if (!Object.hasOwn(value, "project")) report(issues, path, "must have the property \"project\"");
    if (!Object.hasOwn(value, "title")) report(issues, path, "must have the property \"title\"");
    if (!Object.hasOwn(value, "status")) report(issues, path, "must have the property \"status\"");
    if (!Object.hasOwn(value, "category")) report(issues, path, "must have the property \"category\"");
    if (!Object.hasOwn(value, "priority")) report(issues, path, "must have the property \"priority\"");
    if (!Object.hasOwn(value, "labels")) report(issues, path, "must have the property \"labels\"");
    if (!Object.hasOwn(value, "ready")) report(issues, path, "must have the property \"ready\"");
    if (!Object.hasOwn(value, "blockedBy")) report(issues, path, "must have the property \"blockedBy\"");
    if (!Object.hasOwn(value, "order")) report(issues, path, "must have the property \"order\"");
    if (!Object.hasOwn(value, "revision")) report(issues, path, "must have the property \"revision\"");
    if (!Object.hasOwn(value, "updatedAt")) report(issues, path, "must have the property \"updatedAt\"");
    if (!Object.hasOwn(value, "notes")) report(issues, path, "must have the property \"notes\"");
    if (!Object.hasOwn(value, "relations")) report(issues, path, "must have the property \"relations\"");
    if (!Object.hasOwn(value, "children")) report(issues, path, "must have the property \"children\"");
    if (!Object.hasOwn(value, "createdAt")) report(issues, path, "must have the property \"createdAt\"");
    if (!Object.hasOwn(value, "createdBy")) report(issues, path, "must have the property \"createdBy\"");
    if (!Object.hasOwn(value, "links")) report(issues, path, "must have the property \"links\"");
    if (Object.hasOwn(value, "acceptance")) {
      const value1 = value["acceptance"];
      if (!(typeof value1 === "string")) report(issues, [...path, "acceptance"], "must be a string");
      if (typeof value1 === "string") {
        if (Array.from(value1).length < 1) report(issues, [...path, "acceptance"], "must have at least 1 characters");
        if (Array.from(value1).length > 20000) report(issues, [...path, "acceptance"], "must have at most 20000 characters");
      }
    }
    if (Object.hasOwn(value, "assignee")) {
      const value2 = value["assignee"];
      checkAssignee(value2, [...path, "assignee"], issues);
    }
    if (Object.hasOwn(value, "blockedBy")) {
      const value3 = value["blockedBy"];
      if (!Array.isArray(value3)) report(issues, [...path, "blockedBy"], "must be an array");
      if (Array.isArray(value3)) {
        for (const [index4, item5] of value3.entries()) {
          checkIssueId(item5, [...path, "blockedBy", index4], issues);
        }
      }
    }
    if (Object.hasOwn(value, "category")) {
      const value6 = value["category"];
      checkCategory(value6, [...path, "category"], issues);
    }
    if (Object.hasOwn(value, "children")) {
      const value7 = value["children"];
      if (!Array.isArray(value7)) report(issues, [...path, "children"], "must be an array");
      if (Array.isArray(value7)) {
        for (const [index8, item9] of value7.entries()) {
          checkIssueId(item9, [...path, "children", index8], issues);
        }
      }
    }
    if (Object.hasOwn(value, "claim")) {
      const value10 = value["claim"];
      checkClaim(value10, [...path, "claim"], issues);
    }
    if (Object.hasOwn(value, "createdAt")) {
      const value11 = value["createdAt"];
      if (!(typeof value11 === "string")) report(issues, [...path, "createdAt"], "must be a string");
    }
    if (Object.hasOwn(value, "createdBy")) {
      const value12 = value["createdBy"];
      checkActor(value12, [...path, "createdBy"], issues);
    }
    if (Object.hasOwn(value, "description")) {
      const value13 = value["description"];
      if (!(typeof value13 === "string")) report(issues, [...path, "description"], "must be a string");
      if (typeof value13 === "string") {
        if (Array.from(value13).length < 1) report(issues, [...path, "description"], "must have at least 1 characters");
        if (Array.from(value13).length > 20000) report(issues, [...path, "description"], "must have at most 20000 characters");
      }
    }
    if (Object.hasOwn(value, "due")) {
      const value14 = value["due"];
      checkDate(value14, [...path, "due"], issues);
    }
    if (Object.hasOwn(value, "evidence")) {
      const value15 = value["evidence"];
      if (!(typeof value15 === "string")) report(issues, [...path, "evidence"], "must be a string");
      if (typeof value15 === "string") {
        if (Array.from(value15).length < 1) report(issues, [...path, "evidence"], "must have at least 1 characters");
        if (Array.from(value15).length > 20000) report(issues, [...path, "evidence"], "must have at most 20000 characters");
      }
    }
    if (Object.hasOwn(value, "id")) {
      const value16 = value["id"];
      checkIssueId(value16, [...path, "id"], issues);
    }
    if (Object.hasOwn(value, "labels")) {
      const value17 = value["labels"];
      if (!Array.isArray(value17)) report(issues, [...path, "labels"], "must be an array");
      if (Array.isArray(value17)) {
        if (value17.length > 20) report(issues, [...path, "labels"], "must have at most 20 items");
        for (const [index18, item19] of value17.entries()) {
          checkLabel(item19, [...path, "labels", index18], issues);
        }
      }
    }
    if (Object.hasOwn(value, "links")) {
      const value20 = value["links"];
      if (!Array.isArray(value20)) report(issues, [...path, "links"], "must be an array");
      if (Array.isArray(value20)) {
        if (value20.length > 50) report(issues, [...path, "links"], "must have at most 50 items");
        for (const [index21, item22] of value20.entries()) {
          checkLink(item22, [...path, "links", index21], issues);
        }
      }
    }
    if (Object.hasOwn(value, "milestone")) {
      const value23 = value["milestone"];
      if (!(typeof value23 === "string")) report(issues, [...path, "milestone"], "must be a string");
      if (typeof value23 === "string") {
        if (Array.from(value23).length < 1) report(issues, [...path, "milestone"], "must have at least 1 characters");
        if (Array.from(value23).length > 64) report(issues, [...path, "milestone"], "must have at most 64 characters");
      }
    }
    if (Object.hasOwn(value, "notReady")) {
      const value24 = value["notReady"];
      if (!Array.isArray(value24)) report(issues, [...path, "notReady"], "must be an array");
      if (Array.isArray(value24)) {
        if (value24.length > 7) report(issues, [...path, "notReady"], "must have at most 7 items");
        for (const [index25, item26] of value24.entries()) {
          checkNotReadyReason(item26, [...path, "notReady", index25], issues);
        }
      }
    }
    if (Object.hasOwn(value, "notes")) {
      const value27 = value["notes"];
      if (!Array.isArray(value27)) report(issues, [...path, "notes"], "must be an array");
      if (Array.isArray(value27)) {
        if (value27.length > 50) report(issues, [...path, "notes"], "must have at most 50 items");
        for (const [index28, item29] of value27.entries()) {
          checkNote(item29, [...path, "notes", index28], issues);
        }
      }
    }
    if (Object.hasOwn(value, "order")) {
      const value30 = value["order"];
      if (!Number.isFinite(value30)) report(issues, [...path, "order"], "must be a number");
    }
    if (Object.hasOwn(value, "parent")) {
      const value31 = value["parent"];
      checkIssueId(value31, [...path, "parent"], issues);
    }
    if (Object.hasOwn(value, "priority")) {
      const value32 = value["priority"];
      checkPriority(value32, [...path, "priority"], issues);
    }
    if (Object.hasOwn(value, "project")) {
      const value33 = value["project"];
      checkProjectKey(value33, [...path, "project"], issues);
    }
    if (Object.hasOwn(value, "ready")) {
      const value34 = value["ready"];
      if (!(typeof value34 === "boolean")) report(issues, [...path, "ready"], "must be a boolean");
    }
    if (Object.hasOwn(value, "relations")) {
      const value35 = value["relations"];
      if (!Array.isArray(value35)) report(issues, [...path, "relations"], "must be an array");
      if (Array.isArray(value35)) {
        for (const [index36, item37] of value35.entries()) {
          checkRelation(item37, [...path, "relations", index36], issues);
        }
      }
    }
    if (Object.hasOwn(value, "revision")) {
      const value38 = value["revision"];
      if (!Number.isInteger(value38)) report(issues, [...path, "revision"], "must be an integer");
      if (typeof value38 === "number") {
        if (value38 < 1) report(issues, [...path, "revision"], "must be at least 1");
      }
    }
    if (Object.hasOwn(value, "source")) {
      const value39 = value["source"];
      checkSource(value39, [...path, "source"], issues);
    }
    if (Object.hasOwn(value, "status")) {
      const value40 = value["status"];
      checkStatus(value40, [...path, "status"], issues);
    }
    if (Object.hasOwn(value, "title")) {
      const value41 = value["title"];
      if (!(typeof value41 === "string")) report(issues, [...path, "title"], "must be a string");
      if (typeof value41 === "string") {
        if (Array.from(value41).length < 1) report(issues, [...path, "title"], "must have at least 1 characters");
        if (Array.from(value41).length > 200) report(issues, [...path, "title"], "must have at most 200 characters");
      }
    }
    if (Object.hasOwn(value, "updatedAt")) {
      const value42 = value["updatedAt"];
      if (!(typeof value42 === "string")) report(issues, [...path, "updatedAt"], "must be a string");
    }
    if (Object.hasOwn(value, "work")) {
      const value43 = value["work"];
      checkWork(value43, [...path, "work"], issues);
    }
  }
  return issues.length === count;
}

function checkNote(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "text")) report(issues, path, "must have the property \"text\"");
    if (!Object.hasOwn(value, "author")) report(issues, path, "must have the property \"author\"");
    if (!Object.hasOwn(value, "at")) report(issues, path, "must have the property \"at\"");
    if (Object.hasOwn(value, "at")) {
      const value1 = value["at"];
      if (!(typeof value1 === "string")) report(issues, [...path, "at"], "must be a string");
    }
    if (Object.hasOwn(value, "author")) {
      const value2 = value["author"];
      checkActorName(value2, [...path, "author"], issues);
    }
    if (Object.hasOwn(value, "text")) {
      const value3 = value["text"];
      if (!(typeof value3 === "string")) report(issues, [...path, "text"], "must be a string");
      if (typeof value3 === "string") {
        if (Array.from(value3).length < 1) report(issues, [...path, "text"], "must have at least 1 characters");
        if (Array.from(value3).length > 20000) report(issues, [...path, "text"], "must have at most 20000 characters");
      }
    }
  }
  return issues.length === count;
}

function checkRelation(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "kind")) report(issues, path, "must have the property \"kind\"");
    if (!Object.hasOwn(value, "direction")) report(issues, path, "must have the property \"direction\"");
    if (!Object.hasOwn(value, "issue")) report(issues, path, "must have the property \"issue\"");
    if (!Object.hasOwn(value, "title")) report(issues, path, "must have the property \"title\"");
    if (!Object.hasOwn(value, "status")) report(issues, path, "must have the property \"status\"");
    if (!Object.hasOwn(value, "category")) report(issues, path, "must have the property \"category\"");
    if (Object.hasOwn(value, "category")) {
      const value1 = value["category"];
      checkCategory(value1, [...path, "category"], issues);
    }
    if (Object.hasOwn(value, "direction")) {
      const value2 = value["direction"];
      if (!(typeof value2 === "string")) report(issues, [...path, "direction"], "must be a string");
      if (!equalsOneOf(value2, ["outgoing","incoming"])) report(issues, [...path, "direction"], "must be one of \"outgoing\", \"incoming\"");
    }
    if (Object.hasOwn(value, "issue")) {
      const value3 = value["issue"];
      checkIssueId(value3, [...path, "issue"], issues);
    }
    if (Object.hasOwn(value, "kind")) {
      const value4 = value["kind"];
      checkRelationKind(value4, [...path, "kind"], issues);
    }
    if (Object.hasOwn(value, "status")) {
      const value5 = value["status"];
      checkStatus(value5, [...path, "status"], issues);
    }
    if (Object.hasOwn(value, "title")) {
      const value6 = value["title"];
      if (!(typeof value6 === "string")) report(issues, [...path, "title"], "must be a string");
      if (typeof value6 === "string") {
        if (Array.from(value6).length < 1) report(issues, [...path, "title"], "must have at least 1 characters");
        if (Array.from(value6).length > 200) report(issues, [...path, "title"], "must have at most 200 characters");
      }
    }
  }
  return issues.length === count;
}

function checkRelationKind(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!(typeof value === "string")) report(issues, path, "must be a string");
  if (!equalsOneOf(value, ["blocks","related","duplicate","discovered-from","stacked-on"])) report(issues, path, "must be one of \"blocks\", \"related\", \"duplicate\", \"discovered-from\", \"stacked-on\"");
  return issues.length === count;
}

function checkSource(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "name")) report(issues, path, "must have the property \"name\"");
    if (!Object.hasOwn(value, "key")) report(issues, path, "must have the property \"key\"");
    if (Object.hasOwn(value, "key")) {
      const value1 = value["key"];
      if (!(typeof value1 === "string")) report(issues, [...path, "key"], "must be a string");
      if (typeof value1 === "string") {
        if (Array.from(value1).length < 1) report(issues, [...path, "key"], "must have at least 1 characters");
        if (Array.from(value1).length > 200) report(issues, [...path, "key"], "must have at most 200 characters");
      }
    }
    if (Object.hasOwn(value, "name")) {
      const value2 = value["name"];
      if (!(typeof value2 === "string")) report(issues, [...path, "name"], "must be a string");
      if (typeof value2 === "string") {
        if (Array.from(value2).length > 32) report(issues, [...path, "name"], "must have at most 32 characters");
        if (!new RegExp("^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "u").test(value2)) report(issues, [...path, "name"], "must match the pattern ^[a-z][a-z0-9]*(-[a-z0-9]+)*$");
      }
    }
    for (const key3 of Object.keys(value)) {
      if (!(["key","name"].includes(key3))) {
        report(issues, [...path, key3], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkWork(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "commits")) report(issues, path, "must have the property \"commits\"");
    if (Object.hasOwn(value, "branch")) {
      const value1 = value["branch"];
      if (!(typeof value1 === "string")) report(issues, [...path, "branch"], "must be a string");
    }
    if (Object.hasOwn(value, "commits")) {
      const value2 = value["commits"];
      if (!Array.isArray(value2)) report(issues, [...path, "commits"], "must be an array");
      if (Array.isArray(value2)) {
        for (const [index3, item4] of value2.entries()) {
          checkLandedCommit(item4, [...path, "commits", index3], issues);
        }
      }
    }
    if (Object.hasOwn(value, "pullRequest")) {
      const value5 = value["pullRequest"];
      if (!(typeof value5 === "string")) report(issues, [...path, "pullRequest"], "must be a string");
      if (typeof value5 === "string") {
        if (Array.from(value5).length > 2048) report(issues, [...path, "pullRequest"], "must have at most 2048 characters");
        if (!new RegExp("^https://[a-z0-9-]+(\\.[a-z0-9-]+)+(:[0-9]{1,5})?/[^\\s@#?]+$", "u").test(value5)) report(issues, [...path, "pullRequest"], "must match the pattern ^https://[a-z0-9-]+(\\.[a-z0-9-]+)+(:[0-9]{1,5})?/[^\\s@#?]+$");
      }
    }
    for (const key6 of Object.keys(value)) {
      if (!(["branch","commits","pullRequest"].includes(key6))) {
        report(issues, [...path, key6], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkLandedCommit(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "commit")) report(issues, path, "must have the property \"commit\"");
    if (Object.hasOwn(value, "commit")) {
      const value1 = value["commit"];
      checkGitCommit(value1, [...path, "commit"], issues);
    }
    if (Object.hasOwn(value, "url")) {
      const value2 = value["url"];
      if (!(typeof value2 === "string")) report(issues, [...path, "url"], "must be a string");
      if (typeof value2 === "string") {
        if (Array.from(value2).length > 2048) report(issues, [...path, "url"], "must have at most 2048 characters");
        if (!new RegExp("^https://[a-z0-9-]+(\\.[a-z0-9-]+)+(:[0-9]{1,5})?/[^\\s@#?]+$", "u").test(value2)) report(issues, [...path, "url"], "must match the pattern ^https://[a-z0-9-]+(\\.[a-z0-9-]+)+(:[0-9]{1,5})?/[^\\s@#?]+$");
      }
    }
    for (const key3 of Object.keys(value)) {
      if (!(["commit","url"].includes(key3))) {
        report(issues, [...path, key3], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkGitCommit(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!(typeof value === "string")) report(issues, path, "must be a string");
  if (typeof value === "string") {
    if (!new RegExp("^([0-9a-f]{40}|[0-9a-f]{64})$", "u").test(value)) report(issues, path, "must match the pattern ^([0-9a-f]{40}|[0-9a-f]{64})$");
  }
  return issues.length === count;
}

function checkIssueAnswer(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "issue")) report(issues, path, "must have the property \"issue\"");
    if (Object.hasOwn(value, "issue")) {
      const value1 = value["issue"];
      checkIssue(value1, [...path, "issue"], issues);
    }
    if (Object.hasOwn(value, "leftForHuman")) {
      const value2 = value["leftForHuman"];
      if (!(typeof value2 === "boolean")) report(issues, [...path, "leftForHuman"], "must be a boolean");
      if (!equalsOneOf(value2, [true])) report(issues, [...path, "leftForHuman"], "must be true");
    }
  }
  return issues.length === count;
}

function checkIssueSummaryAnswer(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "issue")) report(issues, path, "must have the property \"issue\"");
    if (Object.hasOwn(value, "issue")) {
      const value1 = value["issue"];
      checkIssueSummary(value1, [...path, "issue"], issues);
    }
    if (Object.hasOwn(value, "leftForHuman")) {
      const value2 = value["leftForHuman"];
      if (!(typeof value2 === "boolean")) report(issues, [...path, "leftForHuman"], "must be a boolean");
      if (!equalsOneOf(value2, [true])) report(issues, [...path, "leftForHuman"], "must be true");
    }
  }
  return issues.length === count;
}

function checkProject(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "key")) report(issues, path, "must have the property \"key\"");
    if (!Object.hasOwn(value, "name")) report(issues, path, "must have the property \"name\"");
    if (!Object.hasOwn(value, "workflow")) report(issues, path, "must have the property \"workflow\"");
    if (Object.hasOwn(value, "defaultBranch")) {
      const value1 = value["defaultBranch"];
      if (!(typeof value1 === "string")) report(issues, [...path, "defaultBranch"], "must be a string");
    }
    if (Object.hasOwn(value, "extra")) {
      const value2 = value["extra"];
      checkExtra(value2, [...path, "extra"], issues);
    }
    if (Object.hasOwn(value, "key")) {
      const value3 = value["key"];
      checkProjectKey(value3, [...path, "key"], issues);
    }
    if (Object.hasOwn(value, "name")) {
      const value4 = value["name"];
      if (!(typeof value4 === "string")) report(issues, [...path, "name"], "must be a string");
      if (typeof value4 === "string") {
        if (Array.from(value4).length < 1) report(issues, [...path, "name"], "must have at least 1 characters");
        if (Array.from(value4).length > 100) report(issues, [...path, "name"], "must have at most 100 characters");
      }
    }
    if (Object.hasOwn(value, "oldKeys")) {
      const value5 = value["oldKeys"];
      if (!Array.isArray(value5)) report(issues, [...path, "oldKeys"], "must be an array");
      if (Array.isArray(value5)) {
        for (const [index6, item7] of value5.entries()) {
          checkProjectKey(item7, [...path, "oldKeys", index6], issues);
        }
      }
    }
    if (Object.hasOwn(value, "remote")) {
      const value8 = value["remote"];
      checkRemoteUrl(value8, [...path, "remote"], issues);
    }
    if (Object.hasOwn(value, "repository")) {
      const value9 = value["repository"];
      if (!(typeof value9 === "string")) report(issues, [...path, "repository"], "must be a string");
      if (typeof value9 === "string") {
        if (Array.from(value9).length < 1) report(issues, [...path, "repository"], "must have at least 1 characters");
        if (Array.from(value9).length > 4096) report(issues, [...path, "repository"], "must have at most 4096 characters");
      }
    }
    if (Object.hasOwn(value, "workflow")) {
      const value10 = value["workflow"];
      checkWorkflow(value10, [...path, "workflow"], issues);
    }
  }
  return issues.length === count;
}

function checkExtra(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    for (const [key1, value2] of Object.entries(value)) {
      if (!(typeof value2 === "string")) report(issues, [...path, key1], "must be a string");
      if (typeof value2 === "string") {
        if (Array.from(value2).length < 1) report(issues, [...path, key1], "must have at least 1 characters");
        if (Array.from(value2).length > 300) report(issues, [...path, key1], "must have at most 300 characters");
      }
    }
    for (const key3 of Object.keys(value)) {
      if (typeof key3 === "string") {
        if (Array.from(key3).length > 64) report(issues, [...path, key3], "must have at most 64 characters");
        if (!new RegExp("^[a-z][a-z0-9]*([._-][a-z0-9]+)*$", "u").test(key3)) report(issues, [...path, key3], "must match the pattern ^[a-z][a-z0-9]*([._-][a-z0-9]+)*$");
      }
    }
    if (Object.keys(value).length > 16) report(issues, path, "must have at most 16 properties");
  }
  return issues.length === count;
}

function checkRemoteUrl(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!(typeof value === "string")) report(issues, path, "must be a string");
  if (typeof value === "string") {
    if (Array.from(value).length > 512) report(issues, path, "must have at most 512 characters");
    if (!new RegExp("^https://[a-z0-9-]+(\\.[a-z0-9-]+)+(:[0-9]{1,5})?/[A-Za-z0-9._-]+(/[A-Za-z0-9._-]+)+$", "u").test(value)) report(issues, path, "must match the pattern ^https://[a-z0-9-]+(\\.[a-z0-9-]+)+(:[0-9]{1,5})?/[A-Za-z0-9._-]+(/[A-Za-z0-9._-]+)+$");
  }
  return issues.length === count;
}

function checkWorkflow(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "statuses")) report(issues, path, "must have the property \"statuses\"");
    if (!Object.hasOwn(value, "moves")) report(issues, path, "must have the property \"moves\"");
    if (Object.hasOwn(value, "moves")) {
      const value1 = value["moves"];
      if (!isJsonObject(value1)) report(issues, [...path, "moves"], "must be an object");
      if (isJsonObject(value1)) {
        if (!Object.hasOwn(value1, "claim")) report(issues, [...path, "moves"], "must have the property \"claim\"");
        if (!Object.hasOwn(value1, "review")) report(issues, [...path, "moves"], "must have the property \"review\"");
        if (!Object.hasOwn(value1, "release")) report(issues, [...path, "moves"], "must have the property \"release\"");
        if (Object.hasOwn(value1, "checks")) {
          const value2 = value1["checks"];
          checkStatus(value2, [...path, "moves", "checks"], issues);
        }
        if (Object.hasOwn(value1, "claim")) {
          const value3 = value1["claim"];
          checkStatus(value3, [...path, "moves", "claim"], issues);
        }
        if (Object.hasOwn(value1, "merge")) {
          const value4 = value1["merge"];
          checkStatus(value4, [...path, "moves", "merge"], issues);
        }
        if (Object.hasOwn(value1, "release")) {
          const value5 = value1["release"];
          checkStatus(value5, [...path, "moves", "release"], issues);
        }
        if (Object.hasOwn(value1, "review")) {
          const value6 = value1["review"];
          checkStatus(value6, [...path, "moves", "review"], issues);
        }
        for (const key7 of Object.keys(value1)) {
          if (!(["checks","claim","merge","release","review"].includes(key7))) {
            report(issues, [...path, "moves", key7], "must not be present");
          }
        }
      }
    }
    if (Object.hasOwn(value, "statuses")) {
      const value9 = value["statuses"];
      if (!Array.isArray(value9)) report(issues, [...path, "statuses"], "must be an array");
      if (Array.isArray(value9)) {
        if (value9.length < 3) report(issues, [...path, "statuses"], "must have at least 3 items");
        if (value9.length > 20) report(issues, [...path, "statuses"], "must have at most 20 items");
        for (const [index10, item11] of value9.entries()) {
          checkWorkflowStatus(item11, [...path, "statuses", index10], issues);
        }
      }
    }
    for (const key12 of Object.keys(value)) {
      if (!(["moves","statuses"].includes(key12))) {
        report(issues, [...path, key12], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkWorkflowStatus(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "key")) report(issues, path, "must have the property \"key\"");
    if (!Object.hasOwn(value, "name")) report(issues, path, "must have the property \"name\"");
    if (!Object.hasOwn(value, "category")) report(issues, path, "must have the property \"category\"");
    if (Object.hasOwn(value, "category")) {
      const value1 = value["category"];
      checkCategory(value1, [...path, "category"], issues);
    }
    if (Object.hasOwn(value, "key")) {
      const value2 = value["key"];
      checkStatus(value2, [...path, "key"], issues);
    }
    if (Object.hasOwn(value, "name")) {
      const value3 = value["name"];
      if (!(typeof value3 === "string")) report(issues, [...path, "name"], "must be a string");
      if (typeof value3 === "string") {
        if (Array.from(value3).length < 1) report(issues, [...path, "name"], "must have at least 1 characters");
        if (Array.from(value3).length > 32) report(issues, [...path, "name"], "must have at most 32 characters");
      }
    }
    for (const key4 of Object.keys(value)) {
      if (!(["category","key","name"].includes(key4))) {
        report(issues, [...path, key4], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkProjectWriteResult(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "key")) report(issues, path, "must have the property \"key\"");
    if (!Object.hasOwn(value, "name")) report(issues, path, "must have the property \"name\"");
    if (!Object.hasOwn(value, "workflow")) report(issues, path, "must have the property \"workflow\"");
    if (Object.hasOwn(value, "defaultBranch")) {
      const value1 = value["defaultBranch"];
      if (!(typeof value1 === "string")) report(issues, [...path, "defaultBranch"], "must be a string");
    }
    if (Object.hasOwn(value, "extra")) {
      const value2 = value["extra"];
      checkExtra(value2, [...path, "extra"], issues);
    }
    if (Object.hasOwn(value, "key")) {
      const value3 = value["key"];
      checkProjectKey(value3, [...path, "key"], issues);
    }
    if (Object.hasOwn(value, "name")) {
      const value4 = value["name"];
      if (!(typeof value4 === "string")) report(issues, [...path, "name"], "must be a string");
      if (typeof value4 === "string") {
        if (Array.from(value4).length < 1) report(issues, [...path, "name"], "must have at least 1 characters");
        if (Array.from(value4).length > 100) report(issues, [...path, "name"], "must have at most 100 characters");
      }
    }
    if (Object.hasOwn(value, "oldKeys")) {
      const value5 = value["oldKeys"];
      if (!Array.isArray(value5)) report(issues, [...path, "oldKeys"], "must be an array");
      if (Array.isArray(value5)) {
        for (const [index6, item7] of value5.entries()) {
          checkProjectKey(item7, [...path, "oldKeys", index6], issues);
        }
      }
    }
    if (Object.hasOwn(value, "remote")) {
      const value8 = value["remote"];
      checkRemoteUrl(value8, [...path, "remote"], issues);
    }
    if (Object.hasOwn(value, "repository")) {
      const value9 = value["repository"];
      if (!(typeof value9 === "string")) report(issues, [...path, "repository"], "must be a string");
      if (typeof value9 === "string") {
        if (Array.from(value9).length < 1) report(issues, [...path, "repository"], "must have at least 1 characters");
        if (Array.from(value9).length > 4096) report(issues, [...path, "repository"], "must have at most 4096 characters");
      }
    }
    if (Object.hasOwn(value, "takenFrom")) {
      const value10 = value["takenFrom"];
      checkProjectKey(value10, [...path, "takenFrom"], issues);
    }
    if (Object.hasOwn(value, "workflow")) {
      const value11 = value["workflow"];
      checkWorkflow(value11, [...path, "workflow"], issues);
    }
  }
  return issues.length === count;
}

function checkAuthLoginInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "url")) report(issues, path, "must have the property \"url\"");
    if (Object.hasOwn(value, "label")) {
      const value1 = value["label"];
      if (!(typeof value1 === "string")) report(issues, [...path, "label"], "must be a string");
      if (typeof value1 === "string") {
        if (Array.from(value1).length > 32) report(issues, [...path, "label"], "must have at most 32 characters");
        if (!new RegExp("^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "u").test(value1)) report(issues, [...path, "label"], "must match the pattern ^[a-z][a-z0-9]*(-[a-z0-9]+)*$");
      }
    }
    if (Object.hasOwn(value, "no-open")) {
      const value2 = value["no-open"];
      if (!(typeof value2 === "boolean")) report(issues, [...path, "no-open"], "must be a boolean");
    }
    if (Object.hasOwn(value, "token-file")) {
      const value3 = value["token-file"];
      if (!(typeof value3 === "string")) report(issues, [...path, "token-file"], "must be a string");
      if (typeof value3 === "string") {
        if (Array.from(value3).length < 1) report(issues, [...path, "token-file"], "must have at least 1 characters");
        if (Array.from(value3).length > 4096) report(issues, [...path, "token-file"], "must have at most 4096 characters");
      }
    }
    if (Object.hasOwn(value, "url")) {
      const value4 = value["url"];
      if (!(typeof value4 === "string")) report(issues, [...path, "url"], "must be a string");
      if (typeof value4 === "string") {
        if (Array.from(value4).length < 1) report(issues, [...path, "url"], "must have at least 1 characters");
        if (Array.from(value4).length > 2048) report(issues, [...path, "url"], "must have at most 2048 characters");
      }
    }
    for (const key5 of Object.keys(value)) {
      if (!(["label","no-open","token-file","url"].includes(key5))) {
        report(issues, [...path, key5], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkHistoryQueryInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (Object.hasOwn(value, "asOf")) {
      const value1 = value["asOf"];
      checkAsOf(value1, [...path, "asOf"], issues);
    }
    if (Object.hasOwn(value, "cursor")) {
      const value2 = value["cursor"];
      if (!(typeof value2 === "string")) report(issues, [...path, "cursor"], "must be a string");
      if (typeof value2 === "string") {
        if (Array.from(value2).length < 1) report(issues, [...path, "cursor"], "must have at least 1 characters");
        if (Array.from(value2).length > 512) report(issues, [...path, "cursor"], "must have at most 512 characters");
      }
    }
    if (Object.hasOwn(value, "issue")) {
      const value3 = value["issue"];
      checkIssueId(value3, [...path, "issue"], issues);
    }
    if (Object.hasOwn(value, "limit")) {
      const value4 = value["limit"];
      if (!Number.isInteger(value4)) report(issues, [...path, "limit"], "must be an integer");
      if (typeof value4 === "number") {
        if (value4 < 1) report(issues, [...path, "limit"], "must be at least 1");
        if (value4 > 200) report(issues, [...path, "limit"], "must be at most 200");
      }
    }
    if (Object.hasOwn(value, "project")) {
      const value5 = value["project"];
      checkProjectKey(value5, [...path, "project"], issues);
    }
    for (const key6 of Object.keys(value)) {
      if (!(["asOf","cursor","issue","limit","project"].includes(key6))) {
        report(issues, [...path, key6], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkAsOf(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!(typeof value === "string")) report(issues, path, "must be a string");
  let matched1 = 0;
  {
    const issues2: Issues = [];
    checkTime(value, path, issues2);
    if (issues2.length === 0) matched1 += 1;
  }
  {
    const issues3: Issues = [];
    checkCommitHash(value, path, issues3);
    if (issues3.length === 0) matched1 += 1;
  }
  if (matched1 === 0) report(issues, path, "must match at least one schema of anyOf");
  return issues.length === count;
}

function checkTime(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!(typeof value === "string")) report(issues, path, "must be a string");
  if (typeof value === "string") {
    if (!new RegExp("^([0-9]{4}-((0[13578]|1[02])-(0[1-9]|[12][0-9]|3[01])|(0[469]|11)-(0[1-9]|[12][0-9]|30)|02-(0[1-9]|1[0-9]|2[0-8]))|([0-9]{2}(0[48]|[2468][048]|[13579][26])|([02468][048]|[13579][26])00)-02-29)T([01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9]Z$", "u").test(value)) report(issues, path, "must match the pattern ^([0-9]{4}-((0[13578]|1[02])-(0[1-9]|[12][0-9]|3[01])|(0[469]|11)-(0[1-9]|[12][0-9]|30)|02-(0[1-9]|1[0-9]|2[0-8]))|([0-9]{2}(0[48]|[2468][048]|[13579][26])|([02468][048]|[13579][26])00)-02-29)T([01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9]Z$");
  }
  return issues.length === count;
}

function checkCommitHash(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!(typeof value === "string")) report(issues, path, "must be a string");
  if (typeof value === "string") {
    if (!new RegExp("^[0-9a-f]{7,64}$", "u").test(value)) report(issues, path, "must match the pattern ^[0-9a-f]{7,64}$");
  }
  return issues.length === count;
}

function checkIssueAdvanceInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "commit")) report(issues, path, "must have the property \"commit\"");
    if (!Object.hasOwn(value, "status")) report(issues, path, "must have the property \"status\"");
    if (Object.hasOwn(value, "commit")) {
      const value1 = value["commit"];
      checkGitCommit(value1, [...path, "commit"], issues);
    }
    if (Object.hasOwn(value, "project")) {
      const value2 = value["project"];
      checkProjectKey(value2, [...path, "project"], issues);
    }
    if (Object.hasOwn(value, "reason")) {
      const value3 = value["reason"];
      if (!(typeof value3 === "string")) report(issues, [...path, "reason"], "must be a string");
      if (typeof value3 === "string") {
        if (Array.from(value3).length < 1) report(issues, [...path, "reason"], "must have at least 1 characters");
        if (Array.from(value3).length > 500) report(issues, [...path, "reason"], "must have at most 500 characters");
      }
    }
    if (Object.hasOwn(value, "status")) {
      const value4 = value["status"];
      checkStatus(value4, [...path, "status"], issues);
    }
    for (const key5 of Object.keys(value)) {
      if (!(["commit","project","reason","status"].includes(key5))) {
        report(issues, [...path, key5], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkIssueClaimInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "issue")) report(issues, path, "must have the property \"issue\"");
    if (Object.hasOwn(value, "issue")) {
      const value1 = value["issue"];
      checkIssueId(value1, [...path, "issue"], issues);
    }
    if (Object.hasOwn(value, "worktree")) {
      const value2 = value["worktree"];
      if (!(typeof value2 === "string")) report(issues, [...path, "worktree"], "must be a string");
      if (typeof value2 === "string") {
        if (Array.from(value2).length < 1) report(issues, [...path, "worktree"], "must have at least 1 characters");
        if (Array.from(value2).length > 4096) report(issues, [...path, "worktree"], "must have at most 4096 characters");
        if (!new RegExp("^/", "u").test(value2)) report(issues, [...path, "worktree"], "must match the pattern ^/");
      }
    }
    for (const key3 of Object.keys(value)) {
      if (!(["issue","worktree"].includes(key3))) {
        report(issues, [...path, key3], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkIssueCreateInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "title")) report(issues, path, "must have the property \"title\"");
    if (!Object.hasOwn(value, "acceptance")) report(issues, path, "must have the property \"acceptance\"");
    if (Object.hasOwn(value, "acceptance")) {
      const value1 = value["acceptance"];
      if (!(typeof value1 === "string")) report(issues, [...path, "acceptance"], "must be a string");
      if (typeof value1 === "string") {
        if (Array.from(value1).length < 1) report(issues, [...path, "acceptance"], "must have at least 1 characters");
        if (Array.from(value1).length > 20000) report(issues, [...path, "acceptance"], "must have at most 20000 characters");
        if (!new RegExp("\\S", "u").test(value1)) report(issues, [...path, "acceptance"], "must match the pattern \\S");
      }
    }
    if (Object.hasOwn(value, "assignee")) {
      const value2 = value["assignee"];
      checkAssignee(value2, [...path, "assignee"], issues);
    }
    if (Object.hasOwn(value, "description")) {
      const value3 = value["description"];
      if (!(typeof value3 === "string")) report(issues, [...path, "description"], "must be a string");
      if (typeof value3 === "string") {
        if (Array.from(value3).length < 1) report(issues, [...path, "description"], "must have at least 1 characters");
        if (Array.from(value3).length > 20000) report(issues, [...path, "description"], "must have at most 20000 characters");
      }
    }
    if (Object.hasOwn(value, "discoveredFrom")) {
      const value4 = value["discoveredFrom"];
      checkIssueId(value4, [...path, "discoveredFrom"], issues);
    }
    if (Object.hasOwn(value, "due")) {
      const value5 = value["due"];
      checkDate(value5, [...path, "due"], issues);
    }
    if (Object.hasOwn(value, "key")) {
      const value6 = value["key"];
      if (!(typeof value6 === "string")) report(issues, [...path, "key"], "must be a string");
      if (typeof value6 === "string") {
        if (Array.from(value6).length < 1) report(issues, [...path, "key"], "must have at least 1 characters");
        if (Array.from(value6).length > 128) report(issues, [...path, "key"], "must have at most 128 characters");
      }
    }
    if (Object.hasOwn(value, "labels")) {
      const value7 = value["labels"];
      if (!Array.isArray(value7)) report(issues, [...path, "labels"], "must be an array");
      if (Array.isArray(value7)) {
        if (value7.length > 20) report(issues, [...path, "labels"], "must have at most 20 items");
        for (const [index8, item9] of value7.entries()) {
          checkLabel(item9, [...path, "labels", index8], issues);
        }
      }
    }
    if (Object.hasOwn(value, "milestone")) {
      const value10 = value["milestone"];
      if (!(typeof value10 === "string")) report(issues, [...path, "milestone"], "must be a string");
      if (typeof value10 === "string") {
        if (Array.from(value10).length < 1) report(issues, [...path, "milestone"], "must have at least 1 characters");
        if (Array.from(value10).length > 64) report(issues, [...path, "milestone"], "must have at most 64 characters");
      }
    }
    if (Object.hasOwn(value, "notes")) {
      const value11 = value["notes"];
      if (!(typeof value11 === "string")) report(issues, [...path, "notes"], "must be a string");
      if (typeof value11 === "string") {
        if (Array.from(value11).length < 1) report(issues, [...path, "notes"], "must have at least 1 characters");
        if (Array.from(value11).length > 20000) report(issues, [...path, "notes"], "must have at most 20000 characters");
      }
    }
    if (Object.hasOwn(value, "parent")) {
      const value12 = value["parent"];
      checkIssueId(value12, [...path, "parent"], issues);
    }
    if (Object.hasOwn(value, "priority")) {
      const value13 = value["priority"];
      checkPriority(value13, [...path, "priority"], issues);
    }
    if (Object.hasOwn(value, "project")) {
      const value14 = value["project"];
      checkProjectKey(value14, [...path, "project"], issues);
    }
    if (Object.hasOwn(value, "stackedOn")) {
      const value15 = value["stackedOn"];
      checkIssueId(value15, [...path, "stackedOn"], issues);
    }
    if (Object.hasOwn(value, "status")) {
      const value16 = value["status"];
      checkStatus(value16, [...path, "status"], issues);
    }
    if (Object.hasOwn(value, "title")) {
      const value17 = value["title"];
      if (!(typeof value17 === "string")) report(issues, [...path, "title"], "must be a string");
      if (typeof value17 === "string") {
        if (Array.from(value17).length < 1) report(issues, [...path, "title"], "must have at least 1 characters");
        if (Array.from(value17).length > 200) report(issues, [...path, "title"], "must have at most 200 characters");
      }
    }
    for (const key18 of Object.keys(value)) {
      if (!(["acceptance","assignee","description","discoveredFrom","due","key","labels","milestone","notes","parent","priority","project","stackedOn","status","title"].includes(key18))) {
        report(issues, [...path, key18], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkIssueCreateOutput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "issue")) report(issues, path, "must have the property \"issue\"");
    if (!Object.hasOwn(value, "created")) report(issues, path, "must have the property \"created\"");
    if (Object.hasOwn(value, "created")) {
      const value1 = value["created"];
      if (!(typeof value1 === "boolean")) report(issues, [...path, "created"], "must be a boolean");
    }
    if (Object.hasOwn(value, "issue")) {
      const value2 = value["issue"];
      checkIssueSummary(value2, [...path, "issue"], issues);
    }
  }
  return issues.length === count;
}

function checkIssueFinishInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "issue")) report(issues, path, "must have the property \"issue\"");
    if (!Object.hasOwn(value, "evidence")) report(issues, path, "must have the property \"evidence\"");
    if (Object.hasOwn(value, "confidence")) {
      const value1 = value["confidence"];
      if (!(typeof value1 === "string")) report(issues, [...path, "confidence"], "must be a string");
      if (!equalsOneOf(value1, ["high","medium","low"])) report(issues, [...path, "confidence"], "must be one of \"high\", \"medium\", \"low\"");
    }
    if (Object.hasOwn(value, "evidence")) {
      const value2 = value["evidence"];
      if (!(typeof value2 === "string")) report(issues, [...path, "evidence"], "must be a string");
      if (typeof value2 === "string") {
        if (Array.from(value2).length < 1) report(issues, [...path, "evidence"], "must have at least 1 characters");
        if (Array.from(value2).length > 20000) report(issues, [...path, "evidence"], "must have at most 20000 characters");
      }
    }
    if (Object.hasOwn(value, "humanWords")) {
      const value3 = value["humanWords"];
      if (!(typeof value3 === "string")) report(issues, [...path, "humanWords"], "must be a string");
      if (typeof value3 === "string") {
        if (Array.from(value3).length < 1) report(issues, [...path, "humanWords"], "must have at least 1 characters");
        if (Array.from(value3).length > 400) report(issues, [...path, "humanWords"], "must have at most 400 characters");
        if (!new RegExp("[^\\s\\u200B-\\u200D\\u2060\\uFEFF]", "u").test(value3)) report(issues, [...path, "humanWords"], "must match the pattern [^\\s\\u200B-\\u200D\\u2060\\uFEFF]");
      }
    }
    if (Object.hasOwn(value, "issue")) {
      const value4 = value["issue"];
      checkIssueId(value4, [...path, "issue"], issues);
    }
    for (const key5 of Object.keys(value)) {
      if (!(["confidence","evidence","humanWords","issue"].includes(key5))) {
        report(issues, [...path, key5], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkIssueGetInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "issue")) report(issues, path, "must have the property \"issue\"");
    if (Object.hasOwn(value, "asOf")) {
      const value1 = value["asOf"];
      checkAsOf(value1, [...path, "asOf"], issues);
    }
    if (Object.hasOwn(value, "issue")) {
      const value2 = value["issue"];
      checkIssueId(value2, [...path, "issue"], issues);
    }
    for (const key3 of Object.keys(value)) {
      if (!(["asOf","issue"].includes(key3))) {
        report(issues, [...path, key3], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkIssueImportInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "source")) report(issues, path, "must have the property \"source\"");
    if (!Object.hasOwn(value, "issues")) report(issues, path, "must have the property \"issues\"");
    if (Object.hasOwn(value, "complete")) {
      const value1 = value["complete"];
      if (!(typeof value1 === "boolean")) report(issues, [...path, "complete"], "must be a boolean");
    }
    if (Object.hasOwn(value, "issues")) {
      const value2 = value["issues"];
      if (!Array.isArray(value2)) report(issues, [...path, "issues"], "must be an array");
      if (Array.isArray(value2)) {
        if (value2.length > 2000) report(issues, [...path, "issues"], "must have at most 2000 items");
        for (const [index3, item4] of value2.entries()) {
          checkImportedIssue(item4, [...path, "issues", index3], issues);
        }
      }
    }
    if (Object.hasOwn(value, "project")) {
      const value5 = value["project"];
      checkProjectKey(value5, [...path, "project"], issues);
    }
    if (Object.hasOwn(value, "source")) {
      const value6 = value["source"];
      checkSourceName(value6, [...path, "source"], issues);
    }
    for (const key7 of Object.keys(value)) {
      if (!(["complete","issues","project","source"].includes(key7))) {
        report(issues, [...path, key7], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkSourceName(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!(typeof value === "string")) report(issues, path, "must be a string");
  if (typeof value === "string") {
    if (Array.from(value).length > 32) report(issues, path, "must have at most 32 characters");
    if (!new RegExp("^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "u").test(value)) report(issues, path, "must match the pattern ^[a-z][a-z0-9]*(-[a-z0-9]+)*$");
  }
  return issues.length === count;
}

function checkIssueLinkInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "issue")) report(issues, path, "must have the property \"issue\"");
    if (!Object.hasOwn(value, "kind")) report(issues, path, "must have the property \"kind\"");
    if (!Object.hasOwn(value, "target")) report(issues, path, "must have the property \"target\"");
    if (Object.hasOwn(value, "issue")) {
      const value1 = value["issue"];
      checkIssueId(value1, [...path, "issue"], issues);
    }
    if (Object.hasOwn(value, "kind")) {
      const value2 = value["kind"];
      checkRelationKind(value2, [...path, "kind"], issues);
    }
    if (Object.hasOwn(value, "remove")) {
      const value3 = value["remove"];
      if (!(typeof value3 === "boolean")) report(issues, [...path, "remove"], "must be a boolean");
    }
    if (Object.hasOwn(value, "target")) {
      const value4 = value["target"];
      checkIssueId(value4, [...path, "target"], issues);
    }
    for (const key5 of Object.keys(value)) {
      if (!(["issue","kind","remove","target"].includes(key5))) {
        report(issues, [...path, key5], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkIssueLinkOutput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "issue")) report(issues, path, "must have the property \"issue\"");
    if (!Object.hasOwn(value, "relations")) report(issues, path, "must have the property \"relations\"");
    if (Object.hasOwn(value, "issue")) {
      const value1 = value["issue"];
      checkIssueSummary(value1, [...path, "issue"], issues);
    }
    if (Object.hasOwn(value, "relations")) {
      const value2 = value["relations"];
      if (!Array.isArray(value2)) report(issues, [...path, "relations"], "must be an array");
      if (Array.isArray(value2)) {
        for (const [index3, item4] of value2.entries()) {
          checkRelation(item4, [...path, "relations", index3], issues);
        }
      }
    }
  }
  return issues.length === count;
}

function checkIssueListInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (Object.hasOwn(value, "asOf")) {
      const value1 = value["asOf"];
      checkAsOf(value1, [...path, "asOf"], issues);
    }
    if (Object.hasOwn(value, "assignee")) {
      const value2 = value["assignee"];
      checkAssignee(value2, [...path, "assignee"], issues);
    }
    if (Object.hasOwn(value, "claim")) {
      const value3 = value["claim"];
      if (!(typeof value3 === "string")) report(issues, [...path, "claim"], "must be a string");
      if (!equalsOneOf(value3, ["mine","any","none"])) report(issues, [...path, "claim"], "must be one of \"mine\", \"any\", \"none\"");
    }
    if (Object.hasOwn(value, "cursor")) {
      const value4 = value["cursor"];
      if (!(typeof value4 === "string")) report(issues, [...path, "cursor"], "must be a string");
      if (typeof value4 === "string") {
        if (Array.from(value4).length < 1) report(issues, [...path, "cursor"], "must have at least 1 characters");
        if (Array.from(value4).length > 512) report(issues, [...path, "cursor"], "must have at most 512 characters");
      }
    }
    if (Object.hasOwn(value, "limit")) {
      const value5 = value["limit"];
      if (!Number.isInteger(value5)) report(issues, [...path, "limit"], "must be an integer");
      if (typeof value5 === "number") {
        if (value5 < 1) report(issues, [...path, "limit"], "must be at least 1");
        if (value5 > 200) report(issues, [...path, "limit"], "must be at most 200");
      }
    }
    if (Object.hasOwn(value, "milestone")) {
      const value6 = value["milestone"];
      if (!(typeof value6 === "string")) report(issues, [...path, "milestone"], "must be a string");
      if (typeof value6 === "string") {
        if (Array.from(value6).length < 1) report(issues, [...path, "milestone"], "must have at least 1 characters");
        if (Array.from(value6).length > 64) report(issues, [...path, "milestone"], "must have at most 64 characters");
      }
    }
    if (Object.hasOwn(value, "ready")) {
      const value7 = value["ready"];
      if (!(typeof value7 === "boolean")) report(issues, [...path, "ready"], "must be a boolean");
    }
    if (Object.hasOwn(value, "source")) {
      const value8 = value["source"];
      checkSourceName(value8, [...path, "source"], issues);
    }
    if (Object.hasOwn(value, "text")) {
      const value9 = value["text"];
      if (!(typeof value9 === "string")) report(issues, [...path, "text"], "must be a string");
      if (typeof value9 === "string") {
        if (Array.from(value9).length < 1) report(issues, [...path, "text"], "must have at least 1 characters");
        if (Array.from(value9).length > 200) report(issues, [...path, "text"], "must have at most 200 characters");
      }
    }
    if (Object.hasOwn(value, "where")) {
      const value10 = value["where"];
      if (!Array.isArray(value10)) report(issues, [...path, "where"], "must be an array");
      if (Array.isArray(value10)) {
        if (value10.length > 500) report(issues, [...path, "where"], "must have at most 500 items");
        for (const [index11, item12] of value10.entries()) {
          let matched13 = 0;
          {
            const issues14: Issues = [];
            if (!isJsonObject(item12)) report(issues14, [...path, "where", index11], "must be an object");
            if (isJsonObject(item12)) {
              if (!Object.hasOwn(item12, "field")) report(issues14, [...path, "where", index11], "must have the property \"field\"");
              if (!Object.hasOwn(item12, "op")) report(issues14, [...path, "where", index11], "must have the property \"op\"");
              if (!Object.hasOwn(item12, "values")) report(issues14, [...path, "where", index11], "must have the property \"values\"");
              if (Object.hasOwn(item12, "field")) {
                const value15 = item12["field"];
                if (!equalsOneOf(value15, ["category"])) report(issues14, [...path, "where", index11, "field"], "must be \"category\"");
              }
              if (Object.hasOwn(item12, "op")) {
                const value16 = item12["op"];
                if (!equalsOneOf(value16, ["=","!="])) report(issues14, [...path, "where", index11, "op"], "must be one of \"=\", \"!=\"");
              }
              if (Object.hasOwn(item12, "values")) {
                const value17 = item12["values"];
                if (!Array.isArray(value17)) report(issues14, [...path, "where", index11, "values"], "must be an array");
                if (Array.isArray(value17)) {
                  if (value17.length < 1) report(issues14, [...path, "where", index11, "values"], "must have at least 1 items");
                  for (const [index18, item19] of value17.entries()) {
                    checkCategory(item19, [...path, "where", index11, "values", index18], issues14);
                  }
                }
              }
            }
            if (issues14.length === 0) matched13 += 1;
          }
          {
            const issues20: Issues = [];
            if (!isJsonObject(item12)) report(issues20, [...path, "where", index11], "must be an object");
            if (isJsonObject(item12)) {
              if (!Object.hasOwn(item12, "field")) report(issues20, [...path, "where", index11], "must have the property \"field\"");
              if (!Object.hasOwn(item12, "op")) report(issues20, [...path, "where", index11], "must have the property \"op\"");
              if (!Object.hasOwn(item12, "values")) report(issues20, [...path, "where", index11], "must have the property \"values\"");
              if (Object.hasOwn(item12, "field")) {
                const value21 = item12["field"];
                if (!equalsOneOf(value21, ["id"])) report(issues20, [...path, "where", index11, "field"], "must be \"id\"");
              }
              if (Object.hasOwn(item12, "op")) {
                const value22 = item12["op"];
                if (!equalsOneOf(value22, ["=","!="])) report(issues20, [...path, "where", index11, "op"], "must be one of \"=\", \"!=\"");
              }
              if (Object.hasOwn(item12, "values")) {
                const value23 = item12["values"];
                if (!Array.isArray(value23)) report(issues20, [...path, "where", index11, "values"], "must be an array");
                if (Array.isArray(value23)) {
                  if (value23.length < 1) report(issues20, [...path, "where", index11, "values"], "must have at least 1 items");
                  for (const [index24, item25] of value23.entries()) {
                    checkIssueId(item25, [...path, "where", index11, "values", index24], issues20);
                  }
                }
              }
            }
            if (issues20.length === 0) matched13 += 1;
          }
          {
            const issues26: Issues = [];
            if (!isJsonObject(item12)) report(issues26, [...path, "where", index11], "must be an object");
            if (isJsonObject(item12)) {
              if (!Object.hasOwn(item12, "field")) report(issues26, [...path, "where", index11], "must have the property \"field\"");
              if (!Object.hasOwn(item12, "op")) report(issues26, [...path, "where", index11], "must have the property \"op\"");
              if (!Object.hasOwn(item12, "values")) report(issues26, [...path, "where", index11], "must have the property \"values\"");
              if (Object.hasOwn(item12, "field")) {
                const value27 = item12["field"];
                if (!equalsOneOf(value27, ["labels"])) report(issues26, [...path, "where", index11, "field"], "must be \"labels\"");
              }
              if (Object.hasOwn(item12, "op")) {
                const value28 = item12["op"];
                if (!equalsOneOf(value28, ["=","!="])) report(issues26, [...path, "where", index11, "op"], "must be one of \"=\", \"!=\"");
              }
              if (Object.hasOwn(item12, "values")) {
                const value29 = item12["values"];
                if (!Array.isArray(value29)) report(issues26, [...path, "where", index11, "values"], "must be an array");
                if (Array.isArray(value29)) {
                  if (value29.length < 1) report(issues26, [...path, "where", index11, "values"], "must have at least 1 items");
                  for (const [index30, item31] of value29.entries()) {
                    checkLabel(item31, [...path, "where", index11, "values", index30], issues26);
                  }
                }
              }
            }
            if (issues26.length === 0) matched13 += 1;
          }
          {
            const issues32: Issues = [];
            if (!isJsonObject(item12)) report(issues32, [...path, "where", index11], "must be an object");
            if (isJsonObject(item12)) {
              if (!Object.hasOwn(item12, "field")) report(issues32, [...path, "where", index11], "must have the property \"field\"");
              if (!Object.hasOwn(item12, "op")) report(issues32, [...path, "where", index11], "must have the property \"op\"");
              if (!Object.hasOwn(item12, "values")) report(issues32, [...path, "where", index11], "must have the property \"values\"");
              if (Object.hasOwn(item12, "field")) {
                const value33 = item12["field"];
                if (!equalsOneOf(value33, ["order"])) report(issues32, [...path, "where", index11, "field"], "must be \"order\"");
              }
              if (Object.hasOwn(item12, "op")) {
                const value34 = item12["op"];
                if (!equalsOneOf(value34, ["=","!="])) report(issues32, [...path, "where", index11, "op"], "must be one of \"=\", \"!=\"");
              }
              if (Object.hasOwn(item12, "values")) {
                const value35 = item12["values"];
                if (!Array.isArray(value35)) report(issues32, [...path, "where", index11, "values"], "must be an array");
                if (Array.isArray(value35)) {
                  if (value35.length < 1) report(issues32, [...path, "where", index11, "values"], "must have at least 1 items");
                  for (const [index36, item37] of value35.entries()) {
                    if (!Number.isFinite(item37)) report(issues32, [...path, "where", index11, "values", index36], "must be a number");
                  }
                }
              }
            }
            if (issues32.length === 0) matched13 += 1;
          }
          {
            const issues38: Issues = [];
            if (!isJsonObject(item12)) report(issues38, [...path, "where", index11], "must be an object");
            if (isJsonObject(item12)) {
              if (!Object.hasOwn(item12, "field")) report(issues38, [...path, "where", index11], "must have the property \"field\"");
              if (!Object.hasOwn(item12, "op")) report(issues38, [...path, "where", index11], "must have the property \"op\"");
              if (!Object.hasOwn(item12, "values")) report(issues38, [...path, "where", index11], "must have the property \"values\"");
              if (Object.hasOwn(item12, "field")) {
                const value39 = item12["field"];
                if (!equalsOneOf(value39, ["parent"])) report(issues38, [...path, "where", index11, "field"], "must be \"parent\"");
              }
              if (Object.hasOwn(item12, "op")) {
                const value40 = item12["op"];
                if (!equalsOneOf(value40, ["=","!="])) report(issues38, [...path, "where", index11, "op"], "must be one of \"=\", \"!=\"");
              }
              if (Object.hasOwn(item12, "values")) {
                const value41 = item12["values"];
                if (!Array.isArray(value41)) report(issues38, [...path, "where", index11, "values"], "must be an array");
                if (Array.isArray(value41)) {
                  if (value41.length < 1) report(issues38, [...path, "where", index11, "values"], "must have at least 1 items");
                  for (const [index42, item43] of value41.entries()) {
                    checkIssueId(item43, [...path, "where", index11, "values", index42], issues38);
                  }
                }
              }
            }
            if (issues38.length === 0) matched13 += 1;
          }
          {
            const issues44: Issues = [];
            if (!isJsonObject(item12)) report(issues44, [...path, "where", index11], "must be an object");
            if (isJsonObject(item12)) {
              if (!Object.hasOwn(item12, "field")) report(issues44, [...path, "where", index11], "must have the property \"field\"");
              if (!Object.hasOwn(item12, "op")) report(issues44, [...path, "where", index11], "must have the property \"op\"");
              if (!Object.hasOwn(item12, "values")) report(issues44, [...path, "where", index11], "must have the property \"values\"");
              if (Object.hasOwn(item12, "field")) {
                const value45 = item12["field"];
                if (!equalsOneOf(value45, ["priority"])) report(issues44, [...path, "where", index11, "field"], "must be \"priority\"");
              }
              if (Object.hasOwn(item12, "op")) {
                const value46 = item12["op"];
                if (!equalsOneOf(value46, ["=","!="])) report(issues44, [...path, "where", index11, "op"], "must be one of \"=\", \"!=\"");
              }
              if (Object.hasOwn(item12, "values")) {
                const value47 = item12["values"];
                if (!Array.isArray(value47)) report(issues44, [...path, "where", index11, "values"], "must be an array");
                if (Array.isArray(value47)) {
                  if (value47.length < 1) report(issues44, [...path, "where", index11, "values"], "must have at least 1 items");
                  for (const [index48, item49] of value47.entries()) {
                    checkPriority(item49, [...path, "where", index11, "values", index48], issues44);
                  }
                }
              }
            }
            if (issues44.length === 0) matched13 += 1;
          }
          {
            const issues50: Issues = [];
            if (!isJsonObject(item12)) report(issues50, [...path, "where", index11], "must be an object");
            if (isJsonObject(item12)) {
              if (!Object.hasOwn(item12, "field")) report(issues50, [...path, "where", index11], "must have the property \"field\"");
              if (!Object.hasOwn(item12, "op")) report(issues50, [...path, "where", index11], "must have the property \"op\"");
              if (!Object.hasOwn(item12, "values")) report(issues50, [...path, "where", index11], "must have the property \"values\"");
              if (Object.hasOwn(item12, "field")) {
                const value51 = item12["field"];
                if (!equalsOneOf(value51, ["project"])) report(issues50, [...path, "where", index11, "field"], "must be \"project\"");
              }
              if (Object.hasOwn(item12, "op")) {
                const value52 = item12["op"];
                if (!equalsOneOf(value52, ["=","!="])) report(issues50, [...path, "where", index11, "op"], "must be one of \"=\", \"!=\"");
              }
              if (Object.hasOwn(item12, "values")) {
                const value53 = item12["values"];
                if (!Array.isArray(value53)) report(issues50, [...path, "where", index11, "values"], "must be an array");
                if (Array.isArray(value53)) {
                  if (value53.length < 1) report(issues50, [...path, "where", index11, "values"], "must have at least 1 items");
                  for (const [index54, item55] of value53.entries()) {
                    checkProjectKey(item55, [...path, "where", index11, "values", index54], issues50);
                  }
                }
              }
            }
            if (issues50.length === 0) matched13 += 1;
          }
          {
            const issues56: Issues = [];
            if (!isJsonObject(item12)) report(issues56, [...path, "where", index11], "must be an object");
            if (isJsonObject(item12)) {
              if (!Object.hasOwn(item12, "field")) report(issues56, [...path, "where", index11], "must have the property \"field\"");
              if (!Object.hasOwn(item12, "op")) report(issues56, [...path, "where", index11], "must have the property \"op\"");
              if (!Object.hasOwn(item12, "values")) report(issues56, [...path, "where", index11], "must have the property \"values\"");
              if (Object.hasOwn(item12, "field")) {
                const value57 = item12["field"];
                if (!equalsOneOf(value57, ["revision"])) report(issues56, [...path, "where", index11, "field"], "must be \"revision\"");
              }
              if (Object.hasOwn(item12, "op")) {
                const value58 = item12["op"];
                if (!equalsOneOf(value58, ["=","!="])) report(issues56, [...path, "where", index11, "op"], "must be one of \"=\", \"!=\"");
              }
              if (Object.hasOwn(item12, "values")) {
                const value59 = item12["values"];
                if (!Array.isArray(value59)) report(issues56, [...path, "where", index11, "values"], "must be an array");
                if (Array.isArray(value59)) {
                  if (value59.length < 1) report(issues56, [...path, "where", index11, "values"], "must have at least 1 items");
                  for (const [index60, item61] of value59.entries()) {
                    if (!Number.isInteger(item61)) report(issues56, [...path, "where", index11, "values", index60], "must be an integer");
                    if (typeof item61 === "number") {
                      if (item61 < 1) report(issues56, [...path, "where", index11, "values", index60], "must be at least 1");
                    }
                  }
                }
              }
            }
            if (issues56.length === 0) matched13 += 1;
          }
          {
            const issues62: Issues = [];
            if (!isJsonObject(item12)) report(issues62, [...path, "where", index11], "must be an object");
            if (isJsonObject(item12)) {
              if (!Object.hasOwn(item12, "field")) report(issues62, [...path, "where", index11], "must have the property \"field\"");
              if (!Object.hasOwn(item12, "op")) report(issues62, [...path, "where", index11], "must have the property \"op\"");
              if (!Object.hasOwn(item12, "values")) report(issues62, [...path, "where", index11], "must have the property \"values\"");
              if (Object.hasOwn(item12, "field")) {
                const value63 = item12["field"];
                if (!equalsOneOf(value63, ["status"])) report(issues62, [...path, "where", index11, "field"], "must be \"status\"");
              }
              if (Object.hasOwn(item12, "op")) {
                const value64 = item12["op"];
                if (!equalsOneOf(value64, ["=","!="])) report(issues62, [...path, "where", index11, "op"], "must be one of \"=\", \"!=\"");
              }
              if (Object.hasOwn(item12, "values")) {
                const value65 = item12["values"];
                if (!Array.isArray(value65)) report(issues62, [...path, "where", index11, "values"], "must be an array");
                if (Array.isArray(value65)) {
                  if (value65.length < 1) report(issues62, [...path, "where", index11, "values"], "must have at least 1 items");
                  for (const [index66, item67] of value65.entries()) {
                    checkStatus(item67, [...path, "where", index11, "values", index66], issues62);
                  }
                }
              }
            }
            if (issues62.length === 0) matched13 += 1;
          }
          {
            const issues68: Issues = [];
            if (!isJsonObject(item12)) report(issues68, [...path, "where", index11], "must be an object");
            if (isJsonObject(item12)) {
              if (!Object.hasOwn(item12, "field")) report(issues68, [...path, "where", index11], "must have the property \"field\"");
              if (!Object.hasOwn(item12, "op")) report(issues68, [...path, "where", index11], "must have the property \"op\"");
              if (!Object.hasOwn(item12, "values")) report(issues68, [...path, "where", index11], "must have the property \"values\"");
              if (Object.hasOwn(item12, "field")) {
                const value69 = item12["field"];
                if (!equalsOneOf(value69, ["title"])) report(issues68, [...path, "where", index11, "field"], "must be \"title\"");
              }
              if (Object.hasOwn(item12, "op")) {
                const value70 = item12["op"];
                if (!equalsOneOf(value70, ["=","!="])) report(issues68, [...path, "where", index11, "op"], "must be one of \"=\", \"!=\"");
              }
              if (Object.hasOwn(item12, "values")) {
                const value71 = item12["values"];
                if (!Array.isArray(value71)) report(issues68, [...path, "where", index11, "values"], "must be an array");
                if (Array.isArray(value71)) {
                  if (value71.length < 1) report(issues68, [...path, "where", index11, "values"], "must have at least 1 items");
                  for (const [index72, item73] of value71.entries()) {
                    if (!(typeof item73 === "string")) report(issues68, [...path, "where", index11, "values", index72], "must be a string");
                    if (typeof item73 === "string") {
                      if (Array.from(item73).length < 1) report(issues68, [...path, "where", index11, "values", index72], "must have at least 1 characters");
                      if (Array.from(item73).length > 200) report(issues68, [...path, "where", index11, "values", index72], "must have at most 200 characters");
                    }
                  }
                }
              }
            }
            if (issues68.length === 0) matched13 += 1;
          }
          {
            const issues74: Issues = [];
            if (!isJsonObject(item12)) report(issues74, [...path, "where", index11], "must be an object");
            if (isJsonObject(item12)) {
              if (!Object.hasOwn(item12, "field")) report(issues74, [...path, "where", index11], "must have the property \"field\"");
              if (!Object.hasOwn(item12, "op")) report(issues74, [...path, "where", index11], "must have the property \"op\"");
              if (!Object.hasOwn(item12, "values")) report(issues74, [...path, "where", index11], "must have the property \"values\"");
              if (Object.hasOwn(item12, "field")) {
                const value75 = item12["field"];
                if (!equalsOneOf(value75, ["updatedAt"])) report(issues74, [...path, "where", index11, "field"], "must be \"updatedAt\"");
              }
              if (Object.hasOwn(item12, "op")) {
                const value76 = item12["op"];
                if (!equalsOneOf(value76, ["=","!="])) report(issues74, [...path, "where", index11, "op"], "must be one of \"=\", \"!=\"");
              }
              if (Object.hasOwn(item12, "values")) {
                const value77 = item12["values"];
                if (!Array.isArray(value77)) report(issues74, [...path, "where", index11, "values"], "must be an array");
                if (Array.isArray(value77)) {
                  if (value77.length < 1) report(issues74, [...path, "where", index11, "values"], "must have at least 1 items");
                  for (const [index78, item79] of value77.entries()) {
                    if (!(typeof item79 === "string")) report(issues74, [...path, "where", index11, "values", index78], "must be a string");
                  }
                }
              }
            }
            if (issues74.length === 0) matched13 += 1;
          }
          if (matched13 === 0) report(issues, [...path, "where", index11], "must match at least one schema of anyOf");
        }
      }
    }
    for (const key80 of Object.keys(value)) {
      if (!(["asOf","assignee","claim","cursor","limit","milestone","ready","source","text","where"].includes(key80))) {
        report(issues, [...path, key80], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkIssueListOutput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "items")) report(issues, path, "must have the property \"items\"");
    if (Object.hasOwn(value, "items")) {
      const value1 = value["items"];
      if (!Array.isArray(value1)) report(issues, [...path, "items"], "must be an array");
      if (Array.isArray(value1)) {
        if (value1.length > 200) report(issues, [...path, "items"], "must have at most 200 items");
        for (const [index2, item3] of value1.entries()) {
          checkIssueSummary(item3, [...path, "items", index2], issues);
        }
      }
    }
    if (Object.hasOwn(value, "nextCursor")) {
      const value4 = value["nextCursor"];
      if (!(typeof value4 === "string")) report(issues, [...path, "nextCursor"], "must be a string");
      if (typeof value4 === "string") {
        if (Array.from(value4).length < 1) report(issues, [...path, "nextCursor"], "must have at least 1 characters");
        if (Array.from(value4).length > 512) report(issues, [...path, "nextCursor"], "must have at most 512 characters");
      }
    }
  }
  return issues.length === count;
}

function checkIssueReadyInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (Object.hasOwn(value, "labels")) {
      const value1 = value["labels"];
      if (!Array.isArray(value1)) report(issues, [...path, "labels"], "must be an array");
      if (Array.isArray(value1)) {
        if (value1.length > 10) report(issues, [...path, "labels"], "must have at most 10 items");
        for (const [index2, item3] of value1.entries()) {
          checkLabel(item3, [...path, "labels", index2], issues);
        }
      }
    }
    if (Object.hasOwn(value, "limit")) {
      const value4 = value["limit"];
      if (!Number.isInteger(value4)) report(issues, [...path, "limit"], "must be an integer");
      if (typeof value4 === "number") {
        if (value4 < 1) report(issues, [...path, "limit"], "must be at least 1");
        if (value4 > 50) report(issues, [...path, "limit"], "must be at most 50");
      }
    }
    if (Object.hasOwn(value, "project")) {
      const value5 = value["project"];
      checkProjectKey(value5, [...path, "project"], issues);
    }
    for (const key6 of Object.keys(value)) {
      if (!(["labels","limit","project"].includes(key6))) {
        report(issues, [...path, key6], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkIssueReadyOutput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "items")) report(issues, path, "must have the property \"items\"");
    if (Object.hasOwn(value, "items")) {
      const value1 = value["items"];
      if (!Array.isArray(value1)) report(issues, [...path, "items"], "must be an array");
      if (Array.isArray(value1)) {
        if (value1.length > 50) report(issues, [...path, "items"], "must have at most 50 items");
        for (const [index2, item3] of value1.entries()) {
          checkIssueSummary(item3, [...path, "items", index2], issues);
        }
      }
    }
  }
  return issues.length === count;
}

function checkIssueReleaseInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "issue")) report(issues, path, "must have the property \"issue\"");
    if (Object.hasOwn(value, "confidence")) {
      const value1 = value["confidence"];
      if (!(typeof value1 === "string")) report(issues, [...path, "confidence"], "must be a string");
      if (!equalsOneOf(value1, ["high","medium","low"])) report(issues, [...path, "confidence"], "must be one of \"high\", \"medium\", \"low\"");
    }
    if (Object.hasOwn(value, "humanWords")) {
      const value2 = value["humanWords"];
      if (!(typeof value2 === "string")) report(issues, [...path, "humanWords"], "must be a string");
      if (typeof value2 === "string") {
        if (Array.from(value2).length < 1) report(issues, [...path, "humanWords"], "must have at least 1 characters");
        if (Array.from(value2).length > 400) report(issues, [...path, "humanWords"], "must have at most 400 characters");
        if (!new RegExp("[^\\s\\u200B-\\u200D\\u2060\\uFEFF]", "u").test(value2)) report(issues, [...path, "humanWords"], "must match the pattern [^\\s\\u200B-\\u200D\\u2060\\uFEFF]");
      }
    }
    if (Object.hasOwn(value, "issue")) {
      const value3 = value["issue"];
      checkIssueId(value3, [...path, "issue"], issues);
    }
    if (Object.hasOwn(value, "reason")) {
      const value4 = value["reason"];
      if (!(typeof value4 === "string")) report(issues, [...path, "reason"], "must be a string");
      if (typeof value4 === "string") {
        if (Array.from(value4).length < 1) report(issues, [...path, "reason"], "must have at least 1 characters");
        if (Array.from(value4).length > 500) report(issues, [...path, "reason"], "must have at most 500 characters");
      }
    }
    for (const key5 of Object.keys(value)) {
      if (!(["confidence","humanWords","issue","reason"].includes(key5))) {
        report(issues, [...path, key5], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkIssueUpdateInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "issue")) report(issues, path, "must have the property \"issue\"");
    if (!Object.hasOwn(value, "revision")) report(issues, path, "must have the property \"revision\"");
    if (Object.hasOwn(value, "acceptance")) {
      const value1 = value["acceptance"];
      if (!(typeof value1 === "string")) report(issues, [...path, "acceptance"], "must be a string");
      if (typeof value1 === "string") {
        if (Array.from(value1).length < 1) report(issues, [...path, "acceptance"], "must have at least 1 characters");
        if (Array.from(value1).length > 20000) report(issues, [...path, "acceptance"], "must have at most 20000 characters");
        if (!new RegExp("\\S", "u").test(value1)) report(issues, [...path, "acceptance"], "must match the pattern \\S");
      }
    }
    if (Object.hasOwn(value, "assignee")) {
      const value2 = value["assignee"];
      checkAssignee(value2, [...path, "assignee"], issues);
    }
    if (Object.hasOwn(value, "clear")) {
      const value3 = value["clear"];
      if (!Array.isArray(value3)) report(issues, [...path, "clear"], "must be an array");
      if (Array.isArray(value3)) {
        if (value3.length > 8) report(issues, [...path, "clear"], "must have at most 8 items");
        for (const [index4, item5] of value3.entries()) {
          if (!(typeof item5 === "string")) report(issues, [...path, "clear", index4], "must be a string");
          if (!equalsOneOf(item5, ["parent","assignee","milestone","due","description"])) report(issues, [...path, "clear", index4], "must be one of \"parent\", \"assignee\", \"milestone\", \"due\", \"description\"");
        }
      }
    }
    if (Object.hasOwn(value, "confidence")) {
      const value6 = value["confidence"];
      if (!(typeof value6 === "string")) report(issues, [...path, "confidence"], "must be a string");
      if (!equalsOneOf(value6, ["high","medium","low"])) report(issues, [...path, "confidence"], "must be one of \"high\", \"medium\", \"low\"");
    }
    if (Object.hasOwn(value, "description")) {
      const value7 = value["description"];
      if (!(typeof value7 === "string")) report(issues, [...path, "description"], "must be a string");
      if (typeof value7 === "string") {
        if (Array.from(value7).length < 1) report(issues, [...path, "description"], "must have at least 1 characters");
        if (Array.from(value7).length > 20000) report(issues, [...path, "description"], "must have at most 20000 characters");
      }
    }
    if (Object.hasOwn(value, "due")) {
      const value8 = value["due"];
      checkDate(value8, [...path, "due"], issues);
    }
    if (Object.hasOwn(value, "humanWords")) {
      const value9 = value["humanWords"];
      if (!(typeof value9 === "string")) report(issues, [...path, "humanWords"], "must be a string");
      if (typeof value9 === "string") {
        if (Array.from(value9).length < 1) report(issues, [...path, "humanWords"], "must have at least 1 characters");
        if (Array.from(value9).length > 400) report(issues, [...path, "humanWords"], "must have at most 400 characters");
        if (!new RegExp("[^\\s\\u200B-\\u200D\\u2060\\uFEFF]", "u").test(value9)) report(issues, [...path, "humanWords"], "must match the pattern [^\\s\\u200B-\\u200D\\u2060\\uFEFF]");
      }
    }
    if (Object.hasOwn(value, "issue")) {
      const value10 = value["issue"];
      checkIssueId(value10, [...path, "issue"], issues);
    }
    if (Object.hasOwn(value, "labels")) {
      const value11 = value["labels"];
      if (!Array.isArray(value11)) report(issues, [...path, "labels"], "must be an array");
      if (Array.isArray(value11)) {
        if (value11.length > 20) report(issues, [...path, "labels"], "must have at most 20 items");
        for (const [index12, item13] of value11.entries()) {
          checkLabel(item13, [...path, "labels", index12], issues);
        }
      }
    }
    if (Object.hasOwn(value, "milestone")) {
      const value14 = value["milestone"];
      if (!(typeof value14 === "string")) report(issues, [...path, "milestone"], "must be a string");
      if (typeof value14 === "string") {
        if (Array.from(value14).length < 1) report(issues, [...path, "milestone"], "must have at least 1 characters");
        if (Array.from(value14).length > 64) report(issues, [...path, "milestone"], "must have at most 64 characters");
      }
    }
    if (Object.hasOwn(value, "notes")) {
      const value15 = value["notes"];
      if (!(typeof value15 === "string")) report(issues, [...path, "notes"], "must be a string");
      if (typeof value15 === "string") {
        if (Array.from(value15).length < 1) report(issues, [...path, "notes"], "must have at least 1 characters");
        if (Array.from(value15).length > 20000) report(issues, [...path, "notes"], "must have at most 20000 characters");
      }
    }
    if (Object.hasOwn(value, "order")) {
      const value16 = value["order"];
      if (!Number.isFinite(value16)) report(issues, [...path, "order"], "must be a number");
    }
    if (Object.hasOwn(value, "parent")) {
      const value17 = value["parent"];
      checkIssueId(value17, [...path, "parent"], issues);
    }
    if (Object.hasOwn(value, "priority")) {
      const value18 = value["priority"];
      checkPriority(value18, [...path, "priority"], issues);
    }
    if (Object.hasOwn(value, "reason")) {
      const value19 = value["reason"];
      if (!(typeof value19 === "string")) report(issues, [...path, "reason"], "must be a string");
      if (typeof value19 === "string") {
        if (Array.from(value19).length < 1) report(issues, [...path, "reason"], "must have at least 1 characters");
        if (Array.from(value19).length > 500) report(issues, [...path, "reason"], "must have at most 500 characters");
      }
    }
    if (Object.hasOwn(value, "revision")) {
      const value20 = value["revision"];
      if (!Number.isInteger(value20)) report(issues, [...path, "revision"], "must be an integer");
      if (typeof value20 === "number") {
        if (value20 < 1) report(issues, [...path, "revision"], "must be at least 1");
      }
    }
    if (Object.hasOwn(value, "status")) {
      const value21 = value["status"];
      checkStatus(value21, [...path, "status"], issues);
    }
    if (Object.hasOwn(value, "title")) {
      const value22 = value["title"];
      if (!(typeof value22 === "string")) report(issues, [...path, "title"], "must be a string");
      if (typeof value22 === "string") {
        if (Array.from(value22).length < 1) report(issues, [...path, "title"], "must have at least 1 characters");
        if (Array.from(value22).length > 200) report(issues, [...path, "title"], "must have at most 200 characters");
      }
    }
    for (const key23 of Object.keys(value)) {
      if (!(["acceptance","assignee","clear","confidence","description","due","humanWords","issue","labels","milestone","notes","order","parent","priority","reason","revision","status","title"].includes(key23))) {
        report(issues, [...path, key23], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkIssuesFinishInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "issue")) report(issues, path, "must have the property \"issue\"");
    if (!Object.hasOwn(value, "evidence")) report(issues, path, "must have the property \"evidence\"");
    if (Object.hasOwn(value, "evidence")) {
      const value1 = value["evidence"];
      if (!(typeof value1 === "string")) report(issues, [...path, "evidence"], "must be a string");
      if (typeof value1 === "string") {
        if (Array.from(value1).length < 1) report(issues, [...path, "evidence"], "must have at least 1 characters");
        if (Array.from(value1).length > 20000) report(issues, [...path, "evidence"], "must have at most 20000 characters");
      }
    }
    if (Object.hasOwn(value, "issue")) {
      const value2 = value["issue"];
      if (!Array.isArray(value2)) report(issues, [...path, "issue"], "must be an array");
      if (Array.isArray(value2)) {
        if (value2.length < 1) report(issues, [...path, "issue"], "must have at least 1 items");
        if (value2.length > 50) report(issues, [...path, "issue"], "must have at most 50 items");
        for (const [index3, item4] of value2.entries()) {
          checkIssueId(item4, [...path, "issue", index3], issues);
        }
      }
    }
    for (const key5 of Object.keys(value)) {
      if (!(["evidence","issue"].includes(key5))) {
        report(issues, [...path, key5], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkIssuesFinishOutput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "items")) report(issues, path, "must have the property \"items\"");
    if (Object.hasOwn(value, "items")) {
      const value1 = value["items"];
      if (!Array.isArray(value1)) report(issues, [...path, "items"], "must be an array");
      if (Array.isArray(value1)) {
        if (value1.length > 50) report(issues, [...path, "items"], "must have at most 50 items");
        for (const [index2, item3] of value1.entries()) {
          checkIssueSummary(item3, [...path, "items", index2], issues);
        }
      }
    }
  }
  return issues.length === count;
}

function checkNotificationCreateInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "name")) report(issues, path, "must have the property \"name\"");
    if (!Object.hasOwn(value, "url")) report(issues, path, "must have the property \"url\"");
    if (Object.hasOwn(value, "enabled")) {
      const value1 = value["enabled"];
      if (!(typeof value1 === "boolean")) report(issues, [...path, "enabled"], "must be a boolean");
    }
    if (Object.hasOwn(value, "events")) {
      const value2 = value["events"];
      if (!Array.isArray(value2)) report(issues, [...path, "events"], "must be an array");
      if (Array.isArray(value2)) {
        if (value2.length < 1) report(issues, [...path, "events"], "must have at least 1 items");
        if (value2.length > 4) report(issues, [...path, "events"], "must have at most 4 items");
        for (const [index3, item4] of value2.entries()) {
          checkNotificationEvent(item4, [...path, "events", index3], issues);
        }
      }
    }
    if (Object.hasOwn(value, "format")) {
      const value5 = value["format"];
      checkNotificationFormat(value5, [...path, "format"], issues);
    }
    if (Object.hasOwn(value, "name")) {
      const value6 = value["name"];
      checkNotificationSinkName(value6, [...path, "name"], issues);
    }
    if (Object.hasOwn(value, "project")) {
      const value7 = value["project"];
      checkProjectKey(value7, [...path, "project"], issues);
    }
    if (Object.hasOwn(value, "secret")) {
      const value8 = value["secret"];
      if (!(typeof value8 === "string")) report(issues, [...path, "secret"], "must be a string");
      if (typeof value8 === "string") {
        if (Array.from(value8).length < 1) report(issues, [...path, "secret"], "must have at least 1 characters");
        if (Array.from(value8).length > 512) report(issues, [...path, "secret"], "must have at most 512 characters");
      }
    }
    if (Object.hasOwn(value, "url")) {
      const value9 = value["url"];
      if (!(typeof value9 === "string")) report(issues, [...path, "url"], "must be a string");
      if (typeof value9 === "string") {
        if (Array.from(value9).length < 1) report(issues, [...path, "url"], "must have at least 1 characters");
        if (Array.from(value9).length > 2048) report(issues, [...path, "url"], "must have at most 2048 characters");
      }
    }
    for (const key10 of Object.keys(value)) {
      if (!(["enabled","events","format","name","project","secret","url"].includes(key10))) {
        report(issues, [...path, key10], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkNotificationEvent(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!(typeof value === "string")) report(issues, path, "must be a string");
  if (!equalsOneOf(value, ["human_assigned","decision_needed","review_requested","checks_failed"])) report(issues, path, "must be one of \"human_assigned\", \"decision_needed\", \"review_requested\", \"checks_failed\"");
  return issues.length === count;
}

function checkNotificationFormat(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!(typeof value === "string")) report(issues, path, "must be a string");
  if (!equalsOneOf(value, ["json","discord"])) report(issues, path, "must be one of \"json\", \"discord\"");
  return issues.length === count;
}

function checkNotificationSinkName(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!(typeof value === "string")) report(issues, path, "must be a string");
  if (typeof value === "string") {
    if (Array.from(value).length > 64) report(issues, path, "must have at most 64 characters");
    if (!new RegExp("^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "u").test(value)) report(issues, path, "must match the pattern ^[a-z][a-z0-9]*(-[a-z0-9]+)*$");
  }
  return issues.length === count;
}

function checkNotificationDeleteInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "id")) report(issues, path, "must have the property \"id\"");
    if (Object.hasOwn(value, "id")) {
      const value1 = value["id"];
      checkNotificationSinkId(value1, [...path, "id"], issues);
    }
    for (const key2 of Object.keys(value)) {
      if (!(["id"].includes(key2))) {
        report(issues, [...path, key2], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkNotificationSinkId(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!(typeof value === "string")) report(issues, path, "must be a string");
  if (typeof value === "string") {
    if (Array.from(value).length < 1) report(issues, path, "must have at least 1 characters");
    if (Array.from(value).length > 64) report(issues, path, "must have at most 64 characters");
  }
  return issues.length === count;
}

function checkNotificationTestInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "id")) report(issues, path, "must have the property \"id\"");
    if (Object.hasOwn(value, "id")) {
      const value1 = value["id"];
      checkNotificationSinkId(value1, [...path, "id"], issues);
    }
    for (const key2 of Object.keys(value)) {
      if (!(["id"].includes(key2))) {
        report(issues, [...path, key2], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkNotificationUpdateInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "id")) report(issues, path, "must have the property \"id\"");
    if (Object.hasOwn(value, "clearProject")) {
      const value1 = value["clearProject"];
      if (!(typeof value1 === "boolean")) report(issues, [...path, "clearProject"], "must be a boolean");
    }
    if (Object.hasOwn(value, "clearSecret")) {
      const value2 = value["clearSecret"];
      if (!(typeof value2 === "boolean")) report(issues, [...path, "clearSecret"], "must be a boolean");
    }
    if (Object.hasOwn(value, "enabled")) {
      const value3 = value["enabled"];
      if (!(typeof value3 === "boolean")) report(issues, [...path, "enabled"], "must be a boolean");
    }
    if (Object.hasOwn(value, "events")) {
      const value4 = value["events"];
      if (!Array.isArray(value4)) report(issues, [...path, "events"], "must be an array");
      if (Array.isArray(value4)) {
        if (value4.length < 1) report(issues, [...path, "events"], "must have at least 1 items");
        if (value4.length > 4) report(issues, [...path, "events"], "must have at most 4 items");
        for (const [index5, item6] of value4.entries()) {
          checkNotificationEvent(item6, [...path, "events", index5], issues);
        }
      }
    }
    if (Object.hasOwn(value, "format")) {
      const value7 = value["format"];
      checkNotificationFormat(value7, [...path, "format"], issues);
    }
    if (Object.hasOwn(value, "id")) {
      const value8 = value["id"];
      checkNotificationSinkId(value8, [...path, "id"], issues);
    }
    if (Object.hasOwn(value, "name")) {
      const value9 = value["name"];
      checkNotificationSinkName(value9, [...path, "name"], issues);
    }
    if (Object.hasOwn(value, "project")) {
      const value10 = value["project"];
      checkProjectKey(value10, [...path, "project"], issues);
    }
    if (Object.hasOwn(value, "secret")) {
      const value11 = value["secret"];
      if (!(typeof value11 === "string")) report(issues, [...path, "secret"], "must be a string");
      if (typeof value11 === "string") {
        if (Array.from(value11).length < 1) report(issues, [...path, "secret"], "must have at least 1 characters");
        if (Array.from(value11).length > 512) report(issues, [...path, "secret"], "must have at most 512 characters");
      }
    }
    if (Object.hasOwn(value, "url")) {
      const value12 = value["url"];
      if (!(typeof value12 === "string")) report(issues, [...path, "url"], "must be a string");
      if (typeof value12 === "string") {
        if (Array.from(value12).length < 1) report(issues, [...path, "url"], "must have at least 1 characters");
        if (Array.from(value12).length > 2048) report(issues, [...path, "url"], "must have at most 2048 characters");
      }
    }
    for (const key13 of Object.keys(value)) {
      if (!(["clearProject","clearSecret","enabled","events","format","id","name","project","secret","url"].includes(key13))) {
        report(issues, [...path, key13], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkProgramUpgradeInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (Object.hasOwn(value, "allow-downgrade")) {
      const value1 = value["allow-downgrade"];
      if (!(typeof value1 === "boolean")) report(issues, [...path, "allow-downgrade"], "must be a boolean");
    }
    if (Object.hasOwn(value, "check")) {
      const value2 = value["check"];
      if (!(typeof value2 === "boolean")) report(issues, [...path, "check"], "must be a boolean");
    }
    if (Object.hasOwn(value, "skills")) {
      const value3 = value["skills"];
      if (!(typeof value3 === "boolean")) report(issues, [...path, "skills"], "must be a boolean");
    }
    for (const key4 of Object.keys(value)) {
      if (!(["allow-downgrade","check","skills"].includes(key4))) {
        report(issues, [...path, key4], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkProjectCreateInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "key")) report(issues, path, "must have the property \"key\"");
    if (!Object.hasOwn(value, "name")) report(issues, path, "must have the property \"name\"");
    if (Object.hasOwn(value, "dangerously-take-key")) {
      const value1 = value["dangerously-take-key"];
      if (!(typeof value1 === "boolean")) report(issues, [...path, "dangerously-take-key"], "must be a boolean");
    }
    if (Object.hasOwn(value, "defaultBranch")) {
      const value2 = value["defaultBranch"];
      if (!(typeof value2 === "string")) report(issues, [...path, "defaultBranch"], "must be a string");
      if (typeof value2 === "string") {
        if (Array.from(value2).length < 1) report(issues, [...path, "defaultBranch"], "must have at least 1 characters");
        if (Array.from(value2).length > 255) report(issues, [...path, "defaultBranch"], "must have at most 255 characters");
      }
    }
    if (Object.hasOwn(value, "extra")) {
      const value3 = value["extra"];
      checkExtra(value3, [...path, "extra"], issues);
    }
    if (Object.hasOwn(value, "key")) {
      const value4 = value["key"];
      checkProjectKey(value4, [...path, "key"], issues);
    }
    if (Object.hasOwn(value, "name")) {
      const value5 = value["name"];
      if (!(typeof value5 === "string")) report(issues, [...path, "name"], "must be a string");
      if (typeof value5 === "string") {
        if (Array.from(value5).length < 1) report(issues, [...path, "name"], "must have at least 1 characters");
        if (Array.from(value5).length > 100) report(issues, [...path, "name"], "must have at most 100 characters");
      }
    }
    if (Object.hasOwn(value, "noRemote")) {
      const value6 = value["noRemote"];
      if (!(typeof value6 === "boolean")) report(issues, [...path, "noRemote"], "must be a boolean");
    }
    if (Object.hasOwn(value, "remote")) {
      const value7 = value["remote"];
      if (!(typeof value7 === "string")) report(issues, [...path, "remote"], "must be a string");
      if (typeof value7 === "string") {
        if (Array.from(value7).length < 1) report(issues, [...path, "remote"], "must have at least 1 characters");
        if (Array.from(value7).length > 512) report(issues, [...path, "remote"], "must have at most 512 characters");
      }
    }
    for (const key8 of Object.keys(value)) {
      if (!(["dangerously-take-key","defaultBranch","extra","key","name","noRemote","remote"].includes(key8))) {
        report(issues, [...path, key8], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkProjectListOutput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "items")) report(issues, path, "must have the property \"items\"");
    if (Object.hasOwn(value, "items")) {
      const value1 = value["items"];
      if (!Array.isArray(value1)) report(issues, [...path, "items"], "must be an array");
      if (Array.isArray(value1)) {
        for (const [index2, item3] of value1.entries()) {
          checkProject(item3, [...path, "items", index2], issues);
        }
      }
    }
  }
  return issues.length === count;
}

function checkProjectRebindInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "project")) report(issues, path, "must have the property \"project\"");
    if (Object.hasOwn(value, "project")) {
      const value1 = value["project"];
      checkProjectKey(value1, [...path, "project"], issues);
    }
    if (Object.hasOwn(value, "reason")) {
      const value2 = value["reason"];
      if (!(typeof value2 === "string")) report(issues, [...path, "reason"], "must be a string");
      if (typeof value2 === "string") {
        if (Array.from(value2).length < 1) report(issues, [...path, "reason"], "must have at least 1 characters");
        if (Array.from(value2).length > 500) report(issues, [...path, "reason"], "must have at most 500 characters");
      }
    }
    if (Object.hasOwn(value, "remote")) {
      const value3 = value["remote"];
      if (!(typeof value3 === "string")) report(issues, [...path, "remote"], "must be a string");
      if (typeof value3 === "string") {
        if (Array.from(value3).length < 1) report(issues, [...path, "remote"], "must have at least 1 characters");
        if (Array.from(value3).length > 512) report(issues, [...path, "remote"], "must have at most 512 characters");
      }
    }
    for (const key4 of Object.keys(value)) {
      if (!(["project","reason","remote"].includes(key4))) {
        report(issues, [...path, key4], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkProjectRenameInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "project")) report(issues, path, "must have the property \"project\"");
    if (!Object.hasOwn(value, "key")) report(issues, path, "must have the property \"key\"");
    if (Object.hasOwn(value, "dangerously-take-key")) {
      const value1 = value["dangerously-take-key"];
      if (!(typeof value1 === "boolean")) report(issues, [...path, "dangerously-take-key"], "must be a boolean");
    }
    if (Object.hasOwn(value, "key")) {
      const value2 = value["key"];
      checkProjectKey(value2, [...path, "key"], issues);
    }
    if (Object.hasOwn(value, "project")) {
      const value3 = value["project"];
      checkProjectKey(value3, [...path, "project"], issues);
    }
    if (Object.hasOwn(value, "reason")) {
      const value4 = value["reason"];
      if (!(typeof value4 === "string")) report(issues, [...path, "reason"], "must be a string");
      if (typeof value4 === "string") {
        if (Array.from(value4).length < 1) report(issues, [...path, "reason"], "must have at least 1 characters");
        if (Array.from(value4).length > 500) report(issues, [...path, "reason"], "must have at most 500 characters");
      }
    }
    for (const key5 of Object.keys(value)) {
      if (!(["dangerously-take-key","key","project","reason"].includes(key5))) {
        report(issues, [...path, key5], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkProjectUpdateInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "project")) report(issues, path, "must have the property \"project\"");
    if (Object.hasOwn(value, "bindRepository")) {
      const value1 = value["bindRepository"];
      if (!(typeof value1 === "boolean")) report(issues, [...path, "bindRepository"], "must be a boolean");
    }
    if (Object.hasOwn(value, "defaultBranch")) {
      const value2 = value["defaultBranch"];
      if (!(typeof value2 === "string")) report(issues, [...path, "defaultBranch"], "must be a string");
      if (typeof value2 === "string") {
        if (Array.from(value2).length < 1) report(issues, [...path, "defaultBranch"], "must have at least 1 characters");
        if (Array.from(value2).length > 255) report(issues, [...path, "defaultBranch"], "must have at most 255 characters");
      }
    }
    if (Object.hasOwn(value, "extra")) {
      const value3 = value["extra"];
      checkExtra(value3, [...path, "extra"], issues);
    }
    if (Object.hasOwn(value, "name")) {
      const value4 = value["name"];
      if (!(typeof value4 === "string")) report(issues, [...path, "name"], "must be a string");
      if (typeof value4 === "string") {
        if (Array.from(value4).length < 1) report(issues, [...path, "name"], "must have at least 1 characters");
        if (Array.from(value4).length > 100) report(issues, [...path, "name"], "must have at most 100 characters");
      }
    }
    if (Object.hasOwn(value, "preserveBoundSince")) {
      const value5 = value["preserveBoundSince"];
      if (!(typeof value5 === "boolean")) report(issues, [...path, "preserveBoundSince"], "must be a boolean");
    }
    if (Object.hasOwn(value, "project")) {
      const value6 = value["project"];
      checkProjectKey(value6, [...path, "project"], issues);
    }
    if (Object.hasOwn(value, "reason")) {
      const value7 = value["reason"];
      if (!(typeof value7 === "string")) report(issues, [...path, "reason"], "must be a string");
      if (typeof value7 === "string") {
        if (Array.from(value7).length < 1) report(issues, [...path, "reason"], "must have at least 1 characters");
        if (Array.from(value7).length > 500) report(issues, [...path, "reason"], "must have at most 500 characters");
      }
    }
    if (Object.hasOwn(value, "remote")) {
      const value8 = value["remote"];
      if (!(typeof value8 === "string")) report(issues, [...path, "remote"], "must be a string");
      if (typeof value8 === "string") {
        if (Array.from(value8).length < 1) report(issues, [...path, "remote"], "must have at least 1 characters");
        if (Array.from(value8).length > 512) report(issues, [...path, "remote"], "must have at most 512 characters");
      }
    }
    if (Object.hasOwn(value, "workflow")) {
      const value9 = value["workflow"];
      checkWorkflow(value9, [...path, "workflow"], issues);
    }
    for (const key10 of Object.keys(value)) {
      if (!(["bindRepository","defaultBranch","extra","name","preserveBoundSince","project","reason","remote","workflow"].includes(key10))) {
        report(issues, [...path, key10], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkServerStartInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (Object.hasOwn(value, "foreground")) {
      const value1 = value["foreground"];
      if (!(typeof value1 === "boolean")) report(issues, [...path, "foreground"], "must be a boolean");
    }
    if (Object.hasOwn(value, "origin")) {
      const value2 = value["origin"];
      if (!(typeof value2 === "string")) report(issues, [...path, "origin"], "must be a string");
      if (typeof value2 === "string") {
        if (Array.from(value2).length < 1) report(issues, [...path, "origin"], "must have at least 1 characters");
        if (Array.from(value2).length > 300) report(issues, [...path, "origin"], "must have at most 300 characters");
      }
    }
    if (Object.hasOwn(value, "ui")) {
      const value3 = value["ui"];
      if (!Number.isInteger(value3)) report(issues, [...path, "ui"], "must be an integer");
      if (typeof value3 === "number") {
        if (value3 < 0) report(issues, [...path, "ui"], "must be at least 0");
        if (value3 > 65535) report(issues, [...path, "ui"], "must be at most 65535");
      }
    }
    for (const key4 of Object.keys(value)) {
      if (!(["foreground","origin","ui"].includes(key4))) {
        report(issues, [...path, key4], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkSessionRevokeInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "session")) report(issues, path, "must have the property \"session\"");
    if (Object.hasOwn(value, "session")) {
      const value1 = value["session"];
      checkSessionId(value1, [...path, "session"], issues);
    }
    for (const key2 of Object.keys(value)) {
      if (!(["session"].includes(key2))) {
        report(issues, [...path, key2], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkSessionId(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!(typeof value === "string")) report(issues, path, "must be a string");
  if (typeof value === "string") {
    if (Array.from(value).length < 1) report(issues, path, "must have at least 1 characters");
    if (Array.from(value).length > 128) report(issues, path, "must have at most 128 characters");
  }
  return issues.length === count;
}

function checkTokenCreateInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "label")) report(issues, path, "must have the property \"label\"");
    if (!Object.hasOwn(value, "file")) report(issues, path, "must have the property \"file\"");
    if (Object.hasOwn(value, "file")) {
      const value1 = value["file"];
      if (!(typeof value1 === "string")) report(issues, [...path, "file"], "must be a string");
      if (typeof value1 === "string") {
        if (Array.from(value1).length < 1) report(issues, [...path, "file"], "must have at least 1 characters");
        if (Array.from(value1).length > 4096) report(issues, [...path, "file"], "must have at most 4096 characters");
      }
    }
    if (Object.hasOwn(value, "label")) {
      const value2 = value["label"];
      if (!(typeof value2 === "string")) report(issues, [...path, "label"], "must be a string");
      if (typeof value2 === "string") {
        if (Array.from(value2).length > 32) report(issues, [...path, "label"], "must have at most 32 characters");
        if (!new RegExp("^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "u").test(value2)) report(issues, [...path, "label"], "must match the pattern ^[a-z][a-z0-9]*(-[a-z0-9]+)*$");
      }
    }
    for (const key3 of Object.keys(value)) {
      if (!(["file","label"].includes(key3))) {
        report(issues, [...path, key3], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkTokenRevokeInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "label")) report(issues, path, "must have the property \"label\"");
    if (Object.hasOwn(value, "label")) {
      const value1 = value["label"];
      if (!(typeof value1 === "string")) report(issues, [...path, "label"], "must be a string");
      if (typeof value1 === "string") {
        if (Array.from(value1).length > 32) report(issues, [...path, "label"], "must have at most 32 characters");
        if (!new RegExp("^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "u").test(value1)) report(issues, [...path, "label"], "must match the pattern ^[a-z][a-z0-9]*(-[a-z0-9]+)*$");
      }
    }
    for (const key2 of Object.keys(value)) {
      if (!(["label"].includes(key2))) {
        report(issues, [...path, key2], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkViewDeleteInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "view")) report(issues, path, "must have the property \"view\"");
    if (Object.hasOwn(value, "view")) {
      const value1 = value["view"];
      checkSavedViewId(value1, [...path, "view"], issues);
    }
    for (const key2 of Object.keys(value)) {
      if (!(["view"].includes(key2))) {
        report(issues, [...path, key2], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkSavedViewId(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!(typeof value === "string")) report(issues, path, "must be a string");
  if (typeof value === "string") {
    if (Array.from(value).length > 20) report(issues, path, "must have at most 20 characters");
    if (!new RegExp("^v[1-9][0-9]{0,8}$", "u").test(value)) report(issues, path, "must match the pattern ^v[1-9][0-9]{0,8}$");
  }
  return issues.length === count;
}

function checkViewRenameInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "view")) report(issues, path, "must have the property \"view\"");
    if (!Object.hasOwn(value, "name")) report(issues, path, "must have the property \"name\"");
    if (Object.hasOwn(value, "name")) {
      const value1 = value["name"];
      checkSavedViewName(value1, [...path, "name"], issues);
    }
    if (Object.hasOwn(value, "view")) {
      const value2 = value["view"];
      checkSavedViewId(value2, [...path, "view"], issues);
    }
    for (const key3 of Object.keys(value)) {
      if (!(["name","view"].includes(key3))) {
        report(issues, [...path, key3], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkSavedViewName(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!(typeof value === "string")) report(issues, path, "must be a string");
  if (typeof value === "string") {
    if (Array.from(value).length < 1) report(issues, path, "must have at least 1 characters");
    if (Array.from(value).length > 100) report(issues, path, "must have at most 100 characters");
    if (!new RegExp("\\S", "u").test(value)) report(issues, path, "must match the pattern \\S");
  }
  return issues.length === count;
}

function checkViewSaveInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "name")) report(issues, path, "must have the property \"name\"");
    if (!Object.hasOwn(value, "filter")) report(issues, path, "must have the property \"filter\"");
    if (Object.hasOwn(value, "filter")) {
      const value1 = value["filter"];
      checkSavedViewFilter(value1, [...path, "filter"], issues);
    }
    if (Object.hasOwn(value, "name")) {
      const value2 = value["name"];
      checkSavedViewName(value2, [...path, "name"], issues);
    }
    if (Object.hasOwn(value, "project")) {
      const value3 = value["project"];
      checkProjectKey(value3, [...path, "project"], issues);
    }
    if (Object.hasOwn(value, "replace")) {
      const value4 = value["replace"];
      checkSavedViewId(value4, [...path, "replace"], issues);
    }
    for (const key5 of Object.keys(value)) {
      if (!(["filter","name","project","replace"].includes(key5))) {
        report(issues, [...path, key5], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkSavedViewFilter(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!(typeof value === "string")) report(issues, path, "must be a string");
  if (typeof value === "string") {
    if (Array.from(value).length > 8192) report(issues, path, "must have at most 8192 characters");
  }
  return issues.length === count;
}

function checkWorkspaceExportInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (Object.hasOwn(value, "output")) {
      const value1 = value["output"];
      if (!(typeof value1 === "string")) report(issues, [...path, "output"], "must be a string");
      if (typeof value1 === "string") {
        if (Array.from(value1).length < 1) report(issues, [...path, "output"], "must have at least 1 characters");
        if (Array.from(value1).length > 4096) report(issues, [...path, "output"], "must have at most 4096 characters");
      }
    }
    for (const key2 of Object.keys(value)) {
      if (!(["output"].includes(key2))) {
        report(issues, [...path, key2], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkWorkspaceImportInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (Object.hasOwn(value, "force")) {
      const value1 = value["force"];
      if (!(typeof value1 === "boolean")) report(issues, [...path, "force"], "must be a boolean");
    }
    if (Object.hasOwn(value, "input")) {
      const value2 = value["input"];
      if (!(typeof value2 === "string")) report(issues, [...path, "input"], "must be a string");
      if (typeof value2 === "string") {
        if (Array.from(value2).length < 1) report(issues, [...path, "input"], "must have at least 1 characters");
        if (Array.from(value2).length > 4096) report(issues, [...path, "input"], "must have at most 4096 characters");
      }
    }
    for (const key3 of Object.keys(value)) {
      if (!(["force","input"].includes(key3))) {
        report(issues, [...path, key3], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkWorkspaceInitInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (Object.hasOwn(value, "dangerously-take-key")) {
      const value1 = value["dangerously-take-key"];
      if (!(typeof value1 === "boolean")) report(issues, [...path, "dangerously-take-key"], "must be a boolean");
    }
    if (Object.hasOwn(value, "default-branch")) {
      const value2 = value["default-branch"];
      if (!(typeof value2 === "string")) report(issues, [...path, "default-branch"], "must be a string");
      if (typeof value2 === "string") {
        if (Array.from(value2).length < 1) report(issues, [...path, "default-branch"], "must have at least 1 characters");
        if (Array.from(value2).length > 255) report(issues, [...path, "default-branch"], "must have at most 255 characters");
      }
    }
    if (Object.hasOwn(value, "dry-run")) {
      const value3 = value["dry-run"];
      if (!(typeof value3 === "boolean")) report(issues, [...path, "dry-run"], "must be a boolean");
    }
    if (Object.hasOwn(value, "key")) {
      const value4 = value["key"];
      if (!(typeof value4 === "string")) report(issues, [...path, "key"], "must be a string");
      if (typeof value4 === "string") {
        if (Array.from(value4).length < 1) report(issues, [...path, "key"], "must have at least 1 characters");
        if (Array.from(value4).length > 100) report(issues, [...path, "key"], "must have at most 100 characters");
      }
    }
    if (Object.hasOwn(value, "name")) {
      const value5 = value["name"];
      if (!(typeof value5 === "string")) report(issues, [...path, "name"], "must be a string");
      if (typeof value5 === "string") {
        if (Array.from(value5).length < 1) report(issues, [...path, "name"], "must have at least 1 characters");
        if (Array.from(value5).length > 100) report(issues, [...path, "name"], "must have at most 100 characters");
      }
    }
    for (const key6 of Object.keys(value)) {
      if (!(["dangerously-take-key","default-branch","dry-run","key","name"].includes(key6))) {
        report(issues, [...path, key6], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkWorkspaceInitTextInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "file")) report(issues, path, "must have the property \"file\"");
    if (Object.hasOwn(value, "file")) {
      const value1 = value["file"];
      if (!equalsOneOf(value1, ["SKILL.md","AGENTS.md"])) report(issues, [...path, "file"], "must be one of \"SKILL.md\", \"AGENTS.md\"");
    }
    for (const key2 of Object.keys(value)) {
      if (!(["file"].includes(key2))) {
        report(issues, [...path, key2], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkIssueChangedInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (Object.hasOwn(value, "issue")) {
      const value1 = value["issue"];
      checkIssueId(value1, [...path, "issue"], issues);
    }
    if (Object.hasOwn(value, "project")) {
      const value2 = value["project"];
      checkProjectKey(value2, [...path, "project"], issues);
    }
    for (const key3 of Object.keys(value)) {
      if (!(["issue","project"].includes(key3))) {
        report(issues, [...path, key3], "must not be present");
      }
    }
  }
  return issues.length === count;
}

function checkIssueChangedPayload(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    if (!Object.hasOwn(value, "commit")) report(issues, path, "must have the property \"commit\"");
    if (!Object.hasOwn(value, "at")) report(issues, path, "must have the property \"at\"");
    if (!Object.hasOwn(value, "author")) report(issues, path, "must have the property \"author\"");
    if (!Object.hasOwn(value, "operation")) report(issues, path, "must have the property \"operation\"");
    if (!Object.hasOwn(value, "issues")) report(issues, path, "must have the property \"issues\"");
    if (!Object.hasOwn(value, "projects")) report(issues, path, "must have the property \"projects\"");
    if (Object.hasOwn(value, "at")) {
      const value1 = value["at"];
      if (!(typeof value1 === "string")) report(issues, [...path, "at"], "must be a string");
    }
    if (Object.hasOwn(value, "author")) {
      const value2 = value["author"];
      checkActor(value2, [...path, "author"], issues);
    }
    if (Object.hasOwn(value, "commit")) {
      const value3 = value["commit"];
      checkCommitHash(value3, [...path, "commit"], issues);
    }
    if (Object.hasOwn(value, "cut")) {
      const value4 = value["cut"];
      if (!(typeof value4 === "boolean")) report(issues, [...path, "cut"], "must be a boolean");
      if (!equalsOneOf(value4, [true])) report(issues, [...path, "cut"], "must be true");
    }
    if (Object.hasOwn(value, "issues")) {
      const value5 = value["issues"];
      if (!Array.isArray(value5)) report(issues, [...path, "issues"], "must be an array");
      if (Array.isArray(value5)) {
        if (value5.length > 500) report(issues, [...path, "issues"], "must have at most 500 items");
        for (const [index6, item7] of value5.entries()) {
          checkChangedIssue(item7, [...path, "issues", index6], issues);
        }
      }
    }
    if (Object.hasOwn(value, "operation")) {
      const value8 = value["operation"];
      if (!(typeof value8 === "string")) report(issues, [...path, "operation"], "must be a string");
      if (typeof value8 === "string") {
        if (Array.from(value8).length < 1) report(issues, [...path, "operation"], "must have at least 1 characters");
        if (Array.from(value8).length > 128) report(issues, [...path, "operation"], "must have at most 128 characters");
      }
    }
    if (Object.hasOwn(value, "projects")) {
      const value9 = value["projects"];
      if (!Array.isArray(value9)) report(issues, [...path, "projects"], "must be an array");
      if (Array.isArray(value9)) {
        for (const [index10, item11] of value9.entries()) {
          checkProjectKey(item11, [...path, "projects", index10], issues);
        }
      }
    }
    if (Object.hasOwn(value, "reason")) {
      const value12 = value["reason"];
      if (!(typeof value12 === "string")) report(issues, [...path, "reason"], "must be a string");
      if (typeof value12 === "string") {
        if (Array.from(value12).length < 1) report(issues, [...path, "reason"], "must have at least 1 characters");
        if (Array.from(value12).length > 500) report(issues, [...path, "reason"], "must have at most 500 characters");
      }
    }
  }
  return issues.length === count;
}

function checkViewChangedInput(value: unknown, path: Path, issues: Issues): boolean {
  const count = issues.length;
  if (!isJsonObject(value)) report(issues, path, "must be an object");
  if (isJsonObject(value)) {
    for (const key1 of Object.keys(value)) {
      report(issues, [...path, key1], "must not be present");
    }
  }
  return issues.length === count;
}

export type ActorName = string;
export const ActorName = app.withJsonSchema(
  Schema.String.annotate({ "description": "The name of an actor. An agent's is built from its members, `[<role>]<harness>(<host>)@<worktree directory name>`, each part absent when its member is and `agent` for an absent harness: `[security]claude-code(t3)@fix-login`, `claude-code@fix-login`; through `webmcp`, harness `browser` and no worktree: `browser`. The human's is the login name. The server's own changes are by the agent `quadratique`; a call with no actor is by the agent `agent`." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(420).annotate({ "expected": "a string with at most 420 code points", "identifier": "ActorName" })),
  { "$ref":"#/$defs/ActorName", $defs },
);

export type Principal = { readonly "id": string, readonly "kind": "user" | "token" } & { readonly [x: string]: Schema.Json };
export const Principal = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "id": Schema.String.annotate({ "description": "Authenticated user id or service/workspace token id." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(128).annotate({ "expected": "a string with at most 128 code points" })), "kind": Schema.Literals(["user", "token"]) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "description": "Verified caller identity stamped by the server from authentication.", "identifier": "Principal" }),
  { "$ref":"#/$defs/Principal", $defs },
);

export type Role = string;
export const Role = app.withJsonSchema(
  Schema.String.annotate({ "description": "A kind of work that agents are launched for, such as `security` or `web-design`. Several agents can have one role at once. An invalid `QUADRATIQUE_ROLE` makes the `quadratique` command fail before it calls the server." }).check(Schema.isMaxCodePoints(32).annotate({ "expected": "a string with at most 32 code points" })).check(Schema.isPattern(new globalThis.RegExp("^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "u")).annotate({ "expected": "a string matching the RegExp ^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "identifier": "Role" })),
  { "$ref":"#/$defs/Role", $defs },
);

export type AdminOnly = { readonly [x: string]: Schema.Json };
export const AdminOnly = app.withJsonSchema(
  Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" })).annotate({ "identifier": "AdminOnly" }),
  { "$ref":"#/$defs/AdminOnly", $defs },
);

export type AsOf = string | string;
export const AsOf = app.withJsonSchema(
  Schema.Union([Schema.String.annotate({ "description": "Read the state as of a moment: a `Time` (the last database commit at or before it; before the first, an empty board), or a `CommitHash` (`UnknownCommit` when no single commit has it). Default: now." }).check(Schema.isPattern(new globalThis.RegExp("^([0-9]{4}-((0[13578]|1[02])-(0[1-9]|[12][0-9]|3[01])|(0[469]|11)-(0[1-9]|[12][0-9]|30)|02-(0[1-9]|1[0-9]|2[0-8]))|([0-9]{2}(0[48]|[2468][048]|[13579][26])|([02468][048]|[13579][26])00)-02-29)T([01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9]Z$", "u")).annotate({ "expected": "a string matching the RegExp ^([0-9]{4}-((0[13578]|1[02])-(0[1-9]|[12][0-9]|3[01])|(0[469]|11)-(0[1-9]|[12][0-9]|30)|02-(0[1-9]|1[0-9]|2[0-8]))|([0-9]{2}(0[48]|[2468][048]|[13579][26])|([02468][048]|[13579][26])00)-02-29)T([01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9]Z$" })), Schema.String.annotate({ "description": "Read the state as of a moment: a `Time` (the last database commit at or before it; before the first, an empty board), or a `CommitHash` (`UnknownCommit` when no single commit has it). Default: now." }).check(Schema.isPattern(new globalThis.RegExp("^[0-9a-f]{7,64}$", "u")).annotate({ "expected": "a string matching the RegExp ^[0-9a-f]{7,64}$" }))]).annotate({ "identifier": "AsOf" }),
  { "$ref":"#/$defs/AsOf", $defs },
);

export type Time = string;
export const Time = app.withJsonSchema(
  Schema.String.annotate({ "description": "A moment in UTC, to the second, such as `2030-01-15T09:30:00Z`." }).check(Schema.isPattern(new globalThis.RegExp("^([0-9]{4}-((0[13578]|1[02])-(0[1-9]|[12][0-9]|3[01])|(0[469]|11)-(0[1-9]|[12][0-9]|30)|02-(0[1-9]|1[0-9]|2[0-8]))|([0-9]{2}(0[48]|[2468][048]|[13579][26])|([02468][048]|[13579][26])00)-02-29)T([01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9]Z$", "u")).annotate({ "expected": "a string matching the RegExp ^([0-9]{4}-((0[13578]|1[02])-(0[1-9]|[12][0-9]|3[01])|(0[469]|11)-(0[1-9]|[12][0-9]|30)|02-(0[1-9]|1[0-9]|2[0-8]))|([0-9]{2}(0[48]|[2468][048]|[13579][26])|([02468][048]|[13579][26])00)-02-29)T([01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9]Z$", "identifier": "Time" })),
  { "$ref":"#/$defs/Time", $defs },
);

export type SessionId = string;
export const SessionId = app.withJsonSchema(
  Schema.String.annotate({ "description": "Stable id of a hosted OAuth browser session." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(128).annotate({ "expected": "a string with at most 128 code points", "identifier": "SessionId" })),
  { "$ref":"#/$defs/SessionId", $defs },
);

export type BadCursor = { readonly [x: string]: Schema.Json };
export const BadCursor = app.withJsonSchema(
  Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" })).annotate({ "identifier": "BadCursor" }),
  { "$ref":"#/$defs/BadCursor", $defs },
);

export type IssueId = string;
export const IssueId = app.withJsonSchema(
  Schema.String.annotate({ "description": "An issue, such as `ABC-12`. Derived from the project's renamable key and a server-assigned number; old keys of the project still resolve to the current issue id." }).check(Schema.isMaxCodePoints(20).annotate({ "expected": "a string with at most 20 code points" })).check(Schema.isPattern(new globalThis.RegExp("^[A-Z][A-Z0-9]{1,9}-[1-9][0-9]{0,8}$", "u")).annotate({ "expected": "a string matching the RegExp ^[A-Z][A-Z0-9]{1,9}-[1-9][0-9]{0,8}$", "identifier": "IssueId" })),
  { "$ref":"#/$defs/IssueId", $defs },
);

export type Category = "backlog" | "unstarted" | "started" | "completed" | "canceled";
export const Category = app.withJsonSchema(
  Schema.Literals(["backlog", "unstarted", "started", "completed", "canceled"]).annotate({ "description": "The kind of a status. An issue is resolved when its category is completed or canceled.", "identifier": "Category" }),
  { "$ref":"#/$defs/Category", $defs },
);

export type CommitHash = string;
export const CommitHash = app.withJsonSchema(
  Schema.String.annotate({ "description": "A database commit, by its hash: whole, or its first 7 or more hex digits." }).check(Schema.isPattern(new globalThis.RegExp("^[0-9a-f]{7,64}$", "u")).annotate({ "expected": "a string matching the RegExp ^[0-9a-f]{7,64}$", "identifier": "CommitHash" })),
  { "$ref":"#/$defs/CommitHash", $defs },
);

export type FieldChange = { readonly "after"?: string, readonly "before"?: string, readonly "field": string } & { readonly [x: string]: Schema.Json };
export const FieldChange = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "after": Schema.optionalKey(Schema.String), "before": Schema.optionalKey(Schema.String), "field": Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(64).annotate({ "expected": "a string with at most 64 code points" })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "description": "One field, before and after, each as JSON text; absent: no value. `field` is a member of the issue or of the project, such as `status` or `workflow`. An added note is `notes` with its text in `after` and no `before`.", "identifier": "FieldChange" }),
  { "$ref":"#/$defs/FieldChange", $defs },
);

export type ProjectKey = string;
export const ProjectKey = app.withJsonSchema(
  Schema.String.annotate({ "description": "The key of a project, the prefix of its issue ids, such as `ABC`." }).check(Schema.isMaxCodePoints(10).annotate({ "expected": "a string with at most 10 code points" })).check(Schema.isPattern(new globalThis.RegExp("^[A-Z][A-Z0-9]{1,9}$", "u")).annotate({ "expected": "a string matching the RegExp ^[A-Z][A-Z0-9]{1,9}$", "identifier": "ProjectKey" })),
  { "$ref":"#/$defs/ProjectKey", $defs },
);

export type Date = string;
export const Date = app.withJsonSchema(
  Schema.String.annotate({ "description": "A day, such as `2030-01-15`." }).check(Schema.isPattern(new globalThis.RegExp("^([0-9]{4}-((0[13578]|1[02])-(0[1-9]|[12][0-9]|3[01])|(0[469]|11)-(0[1-9]|[12][0-9]|30)|02-(0[1-9]|1[0-9]|2[0-8]))|([0-9]{2}(0[48]|[2468][048]|[13579][26])|([02468][048]|[13579][26])00)-02-29)$", "u")).annotate({ "expected": "a string matching the RegExp ^([0-9]{4}-((0[13578]|1[02])-(0[1-9]|[12][0-9]|3[01])|(0[469]|11)-(0[1-9]|[12][0-9]|30)|02-(0[1-9]|1[0-9]|2[0-8]))|([0-9]{2}(0[48]|[2468][048]|[13579][26])|([02468][048]|[13579][26])00)-02-29)$", "identifier": "Date" })),
  { "$ref":"#/$defs/Date", $defs },
);

export type Label = string;
export const Label = app.withJsonSchema(
  Schema.String.check(Schema.isMaxCodePoints(48).annotate({ "expected": "a string with at most 48 code points" })).check(Schema.isPattern(new globalThis.RegExp("^[a-z0-9]+([:._-][a-z0-9]+)*$", "u")).annotate({ "expected": "a string matching the RegExp ^[a-z0-9]+([:._-][a-z0-9]+)*$", "identifier": "Label" })),
  { "$ref":"#/$defs/Label", $defs },
);

export type NotReadyReason = "category" | "blocked" | "children" | "stacked" | "assigned" | "claimed" | "mine";
export const NotReadyReason = app.withJsonSchema(
  Schema.Literals(["category", "blocked", "children", "stacked", "assigned", "claimed", "mine"]).annotate({ "description": "`category`: the status is not of the unstarted category. `blocked`: a blocker of the issue or of an ancestor is unresolved. `children`: a child is unresolved. `stacked`: the unresolved issue is stacked on an issue that is before the workflow's `review` status or canceled, or, when nobody holds it, on an issue in review whose branch the caller's branch does not contain. `assigned`: the issue is assigned, and not to the caller. `claimed`: someone else holds it. `mine`: the caller holds it, as `Claim` defines the holder.", "identifier": "NotReadyReason" }),
  { "$ref":"#/$defs/NotReadyReason", $defs },
);

export type Priority = number;
export const Priority = app.withJsonSchema(
  Schema.Number.annotate({ "description": "0 none, 1 urgent, 2 high, 3 medium, 4 low." }).check(Schema.isInt().annotate({ "expected": "an integer" })).check(Schema.isGreaterThanOrEqualTo(0).annotate({ "expected": "a value greater than or equal to 0" })).check(Schema.isLessThanOrEqualTo(4).annotate({ "expected": "a value less than or equal to 4", "identifier": "Priority" })),
  { "$ref":"#/$defs/Priority", $defs },
);

export type Status = string;
export const Status = app.withJsonSchema(
  Schema.String.annotate({ "description": "A status of the project's workflow, by its key, such as `in-review`. Rules read its category, its place in the workflow's `statuses` and the workflow's `moves`, never its key." }).check(Schema.isMaxCodePoints(32).annotate({ "expected": "a string with at most 32 code points" })).check(Schema.isPattern(new globalThis.RegExp("^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "u")).annotate({ "expected": "a string matching the RegExp ^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "identifier": "Status" })),
  { "$ref":"#/$defs/Status", $defs },
);

export type Extra = { readonly [x: string]: string };
export const Extra = app.withJsonSchema(
  Schema.Record(Schema.String, Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(300).annotate({ "expected": "a string with at most 300 code points" }))).annotate({ "description": "Free fields, string to string." }).check(Schema.isMaxProperties(16).annotate({ "expected": "a value with at most 16 entries" })).check(Schema.isPropertyNames(Schema.String.check(Schema.isMaxCodePoints(64).annotate({ "expected": "a string with at most 64 code points" })).check(Schema.isPattern(new globalThis.RegExp("^[a-z][a-z0-9]*([._-][a-z0-9]+)*$", "u")).annotate({ "expected": "a string matching the RegExp ^[a-z][a-z0-9]*([._-][a-z0-9]+)*$" }))).annotate({ "expected": "an object with property names matching the schema", "identifier": "Extra" })),
  { "$ref":"#/$defs/Extra", $defs },
);

export type GitCommit = string;
export const GitCommit = app.withJsonSchema(
  Schema.String.annotate({ "description": "A git commit, by its whole hash: 40 lowercase hexadecimal digits, or 64 in a SHA-256 repository." }).check(Schema.isPattern(new globalThis.RegExp("^([0-9a-f]{40}|[0-9a-f]{64})$", "u")).annotate({ "expected": "a string matching the RegExp ^([0-9a-f]{40}|[0-9a-f]{64})$", "identifier": "GitCommit" })),
  { "$ref":"#/$defs/GitCommit", $defs },
);

export type HumanOnly = { readonly [x: string]: Schema.Json };
export const HumanOnly = app.withJsonSchema(
  Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" })).annotate({ "identifier": "HumanOnly" }),
  { "$ref":"#/$defs/HumanOnly", $defs },
);

export type SourceKey = string;
export const SourceKey = app.withJsonSchema(
  Schema.String.annotate({ "description": "The issue's key in its source, the same from import to import." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(200).annotate({ "expected": "a string with at most 200 code points", "identifier": "SourceKey" })),
  { "$ref":"#/$defs/SourceKey", $defs },
);

export type Link = { readonly "id": string, readonly "kind": string };
export const Link = app.withJsonSchema(
  checked(Schema.Struct({ "id": Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(500).annotate({ "expected": "a string with at most 500 code points" })), "kind": Schema.String.check(Schema.isMaxCodePoints(32).annotate({ "expected": "a string with at most 32 code points" })).check(Schema.isPattern(new globalThis.RegExp("^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "u")).annotate({ "expected": "a string matching the RegExp ^[a-z][a-z0-9]*(-[a-z0-9]+)*$" })) }).annotate({ "description": "A reference: what the issue is about, such as a file (`file`), in a kind that the source names. It changes nothing else.", "identifier": "Link" }), checkLink),
  { "$ref":"#/$defs/Link", $defs },
);

export type InvalidRemote = { readonly "remote": string } & { readonly [x: string]: Schema.Json };
export const InvalidRemote = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "remote": Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(512).annotate({ "expected": "a string with at most 512 code points" })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "identifier": "InvalidRemote" }),
  { "$ref":"#/$defs/InvalidRemote", $defs },
);

export type RelationKind = "blocks" | "related" | "duplicate" | "discovered-from" | "stacked-on";
export const RelationKind = app.withJsonSchema(
  Schema.Literals(["blocks", "related", "duplicate", "discovered-from", "stacked-on"]).annotate({ "description": "`A blocks B`: B is not ready while A is unresolved. `A duplicate B`: A tracks the same work as B. `A discovered-from B`: A was found while working on B. `A stacked-on B`: A's branch starts from B's branch; A is ready once B is in review, for a caller whose branch contains B's, or once B is merged, and A moves to the `merge` status only after B. Only `blocks` and `stacked-on` affect readiness.", "identifier": "RelationKind" }),
  { "$ref":"#/$defs/RelationKind", $defs },
);

export type Source = { readonly "key": string, readonly "name": string };
export const Source = app.withJsonSchema(
  checked(Schema.Struct({ "key": Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(200).annotate({ "expected": "a string with at most 200 code points" })), "name": Schema.String.check(Schema.isMaxCodePoints(32).annotate({ "expected": "a string with at most 32 code points" })).check(Schema.isPattern(new globalThis.RegExp("^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "u")).annotate({ "expected": "a string matching the RegExp ^[a-z][a-z0-9]*(-[a-z0-9]+)*$" })) }).annotate({ "description": "Where an imported issue comes from: its source and its key there; absent for an issue made by hand. The next complete import of the source finishes the issue when its key is gone.", "identifier": "Source" }), checkSource),
  { "$ref":"#/$defs/Source", $defs },
);

export type Move = "claim" | "review" | "merge" | "release" | "checks";
export const Move = app.withJsonSchema(
  Schema.Literals(["claim", "review", "merge", "release", "checks"]).annotate({ "description": "A member of a workflow's `moves`.", "identifier": "Move" }),
  { "$ref":"#/$defs/Move", $defs },
);

export type SavedViewId = string;
export const SavedViewId = app.withJsonSchema(
  Schema.String.annotate({ "description": "A saved view, such as `v3`. The server gives the id; it never changes and no other view of the data folder ever has it." }).check(Schema.isMaxCodePoints(20).annotate({ "expected": "a string with at most 20 code points" })).check(Schema.isPattern(new globalThis.RegExp("^v[1-9][0-9]{0,8}$", "u")).annotate({ "expected": "a string matching the RegExp ^v[1-9][0-9]{0,8}$", "identifier": "SavedViewId" })),
  { "$ref":"#/$defs/SavedViewId", $defs },
);

export type NoProject = { readonly [x: string]: Schema.Json };
export const NoProject = app.withJsonSchema(
  Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" })).annotate({ "identifier": "NoProject" }),
  { "$ref":"#/$defs/NoProject", $defs },
);

export type NoWorkingCopy = { readonly [x: string]: Schema.Json };
export const NoWorkingCopy = app.withJsonSchema(
  Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" })).annotate({ "identifier": "NoWorkingCopy" }),
  { "$ref":"#/$defs/NoWorkingCopy", $defs },
);

export type NotFound = { readonly "id": string, readonly "kind": "issue" | "project" | "view" | "session" | "notification" } & { readonly [x: string]: Schema.Json };
export const NotFound = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "id": Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(64).annotate({ "expected": "a string with at most 64 code points" })), "kind": Schema.Literals(["issue", "project", "view", "session", "notification"]) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "identifier": "NotFound" }),
  { "$ref":"#/$defs/NotFound", $defs },
);

export type NotificationEvent = "human_assigned" | "decision_needed" | "review_requested" | "checks_failed";
export const NotificationEvent = app.withJsonSchema(
  Schema.Literals(["human_assigned", "decision_needed", "review_requested", "checks_failed"]).annotate({ "description": "High-signal commit event that can trigger an outgoing notification.", "identifier": "NotificationEvent" }),
  { "$ref":"#/$defs/NotificationEvent", $defs },
);

export type NotificationFormat = "json" | "discord";
export const NotificationFormat = app.withJsonSchema(
  Schema.Literals(["json", "discord"]).annotate({ "description": "Payload format for an outgoing notification sink: canonical JSON (`json`) or Discord embed (`discord`).", "identifier": "NotificationFormat" }),
  { "$ref":"#/$defs/NotificationFormat", $defs },
);

export type NotificationSinkId = string;
export const NotificationSinkId = app.withJsonSchema(
  Schema.String.annotate({ "description": "Stable server-assigned id of a notification sink, such as `snk_...`." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(64).annotate({ "expected": "a string with at most 64 code points", "identifier": "NotificationSinkId" })),
  { "$ref":"#/$defs/NotificationSinkId", $defs },
);

export type NotificationSinkName = string;
export const NotificationSinkName = app.withJsonSchema(
  Schema.String.annotate({ "description": "Unique lowercase slug name of a notification sink, such as `ops-discord` or `ci-webhook`." }).check(Schema.isMaxCodePoints(64).annotate({ "expected": "a string with at most 64 code points" })).check(Schema.isPattern(new globalThis.RegExp("^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "u")).annotate({ "expected": "a string matching the RegExp ^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "identifier": "NotificationSinkName" })),
  { "$ref":"#/$defs/NotificationSinkName", $defs },
);

export type RemoteUrl = string;
export const RemoteUrl = app.withJsonSchema(
  Schema.String.annotate({ "description": "Canonical HTTPS URL of a hosted Git repository (GitHub, GitLab including subgroups, Forgejo/Gitea, or Bitbucket), with credentials and `.git` stripped." }).check(Schema.isMaxCodePoints(512).annotate({ "expected": "a string with at most 512 code points" })).check(Schema.isPattern(new globalThis.RegExp("^https:\\/\\/[a-z0-9-]+(\\.[a-z0-9-]+)+(:[0-9]{1,5})?\\/[A-Za-z0-9._-]+(\\/[A-Za-z0-9._-]+)+$", "u")).annotate({ "expected": "a string matching the RegExp ^https:\\/\\/[a-z0-9-]+(\\.[a-z0-9-]+)+(:[0-9]{1,5})?\\/[A-Za-z0-9._-]+(\\/[A-Za-z0-9._-]+)+$", "identifier": "RemoteUrl" })),
  { "$ref":"#/$defs/RemoteUrl", $defs },
);

export type SavedViewFilter = string;
export const SavedViewFilter = app.withJsonSchema(
  Schema.String.annotate({ "description": "The filters of a saved view, as the query of the web app's address that shows them, such as `label=web&ready=true`. Empty for no filter. The server keeps it as it is given. The limit is about twice the longest query the web app's filters can make (4,265 characters: every list at its cap and a search of 200 four-byte characters, percent-encoded)." }).check(Schema.isMaxCodePoints(8192).annotate({ "expected": "a string with at most 8192 code points", "identifier": "SavedViewFilter" })),
  { "$ref":"#/$defs/SavedViewFilter", $defs },
);

export type SavedViewName = string;
export const SavedViewName = app.withJsonSchema(
  Schema.String.annotate({ "description": "The name of a saved view. The server keeps it without its leading and trailing spaces. Two views never have names that are the same once trimmed and lowercased." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(100).annotate({ "expected": "a string with at most 100 code points" })).check(Schema.isPattern(new globalThis.RegExp("\\S", "u")).annotate({ "expected": "a string matching the RegExp \\S", "identifier": "SavedViewName" })),
  { "$ref":"#/$defs/SavedViewName", $defs },
);

export type SavedViewRevision = number;
export const SavedViewRevision = app.withJsonSchema(
  Schema.Number.annotate({ "description": "The revision of the list of saved views. It grows with each database commit that changes the list and never goes back: of two lists, the one with the higher revision is newer." }).check(Schema.isInt().annotate({ "expected": "an integer" })).check(Schema.isGreaterThanOrEqualTo(0).annotate({ "expected": "a value greater than or equal to 0", "identifier": "SavedViewRevision" })),
  { "$ref":"#/$defs/SavedViewRevision", $defs },
);

export type SourceName = string;
export const SourceName = app.withJsonSchema(
  Schema.String.annotate({ "description": "The system that imported issues come from, such as `linter`, `scanner` or `errors`." }).check(Schema.isMaxCodePoints(32).annotate({ "expected": "a string with at most 32 code points" })).check(Schema.isPattern(new globalThis.RegExp("^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "u")).annotate({ "expected": "a string matching the RegExp ^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "identifier": "SourceName" })),
  { "$ref":"#/$defs/SourceName", $defs },
);

export type TooManyViews = { readonly "most": 100 } & { readonly [x: string]: Schema.Json };
export const TooManyViews = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "most": Schema.Literal(100) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "identifier": "TooManyViews" }),
  { "$ref":"#/$defs/TooManyViews", $defs },
);

export type UnknownCommit = { readonly "commit": string } & { readonly [x: string]: Schema.Json };
export const UnknownCommit = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "commit": Schema.String.check(Schema.isPattern(new globalThis.RegExp("^[0-9a-f]{7,64}$", "u")).annotate({ "expected": "a string matching the RegExp ^[0-9a-f]{7,64}$" })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "identifier": "UnknownCommit" }),
  { "$ref":"#/$defs/UnknownCommit", $defs },
);

export type Note = { readonly "at": string, readonly "author": ActorName, readonly "text": string } & { readonly [x: string]: Schema.Json };
export const Note = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "at": Schema.String.annotate({ "format": "date-time" }), "author": ActorName, "text": Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(20000).annotate({ "expected": "a string with at most 20000 code points" })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "description": "One note on an issue, for whoever comes next. Notes only grow: none is changed or removed.", "identifier": "Note" }),
  { "$ref":"#/$defs/Note", $defs },
);

export type Actor = { readonly "harness"?: string, readonly "host"?: string, readonly "hostThread"?: string, readonly "kind": "human" | "agent", readonly "model"?: string, readonly "name": ActorName, readonly "parent"?: ActorName, readonly "principal"?: Principal, readonly "role"?: Role, readonly "session"?: string } & { readonly [x: string]: Schema.Json };
export const Actor = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "harness": Schema.optionalKey(Schema.String.annotate({ "description": "The coding agent, such as `claude-code` or `codex`." }).check(Schema.isMaxCodePoints(64).annotate({ "expected": "a string with at most 64 code points" })).check(Schema.isPattern(new globalThis.RegExp("^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "u")).annotate({ "expected": "a string matching the RegExp ^[a-z][a-z0-9]*(-[a-z0-9]+)*$" }))), "host": Schema.optionalKey(Schema.String.annotate({ "description": "What runs the harness, such as `t3`." }).check(Schema.isMaxCodePoints(64).annotate({ "expected": "a string with at most 64 code points" })).check(Schema.isPattern(new globalThis.RegExp("^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "u")).annotate({ "expected": "a string matching the RegExp ^[a-z][a-z0-9]*(-[a-z0-9]+)*$" }))), "hostThread": Schema.optionalKey(Schema.String.annotate({ "description": "The id of the host's thread or session that runs the agent." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(200).annotate({ "expected": "a string with at most 200 code points" }))), "kind": Schema.Literals(["human", "agent"]), "model": Schema.optionalKey(Schema.String.annotate({ "description": "The model of the agent." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(128).annotate({ "expected": "a string with at most 128 code points" }))), "name": ActorName, "parent": Schema.optionalKey(Schema.suspend((): Schema.Codec<ActorName> => ActorName).annotate({ "description": "The actor that started this one: the agent whose subagent this is, or that delegated the work." })), "principal": Schema.optionalKey(Principal), "role": Schema.optionalKey(Role), "session": Schema.optionalKey(Schema.String.annotate({ "description": "The id of the harness's own session." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(200).annotate({ "expected": "a string with at most 200 code points" }))) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "description": "Who made a change: verified `principal` stamped by the server when authenticated, plus self-declared kind and agent metadata.", "identifier": "Actor" }),
  { "$ref":"#/$defs/Actor", $defs },
);

export type Assignee = { readonly "kind": "human", readonly "user"?: string } | { readonly "kind": "agent", readonly "role": Role };
export const Assignee = app.withJsonSchema(
  checked(Schema.Union([Schema.Struct({ "kind": Schema.Literal("human"), "user": Schema.optionalKey(Schema.String.annotate({ "description": "Optional teammate user id; absent means any human." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(128).annotate({ "expected": "a string with at most 128 code points" }))) }), Schema.Struct({ "kind": Schema.Literal("agent"), "role": Role })], { mode: "oneOf" }).annotate({ "description": "Who must act on the issue: any human, a specific teammate (`user`), or any agent with one role. An issue assigned to someone is ready only for them; one assigned to nobody is ready for everyone. On an issue assigned to a human, an agent cannot claim it or change its status or its assignee.", "identifier": "Assignee" }), checkAssignee),
  { "$ref":"#/$defs/Assignee", $defs },
);

export type AuthSession = { readonly "createdAt": Time, readonly "current": boolean, readonly "expiresAt": Time, readonly "id": SessionId, readonly "lastSeenAt": Time, readonly "userAgent"?: string } & { readonly [x: string]: Schema.Json };
export const AuthSession = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "createdAt": Time, "current": Schema.Boolean.annotate({ "description": "True when this session is the caller's current browser session." }), "expiresAt": Time, "id": SessionId, "lastSeenAt": Time, "userAgent": Schema.optionalKey(Schema.String.annotate({ "description": "User-Agent recorded when the session was created." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(512).annotate({ "expected": "a string with at most 512 code points" }))) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "description": "An active hosted browser session belonging to the authenticated caller.", "identifier": "AuthSession" }),
  { "$ref":"#/$defs/AuthSession", $defs },
);

export type BaseNotMerged = { readonly "bases": ReadonlyArray<IssueId>, readonly "issue": IssueId } & { readonly [x: string]: Schema.Json };
export const BaseNotMerged = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "bases": Schema.Array(IssueId).annotate({ "description": "The issues it is stacked on that are not merged: not in the workflow's `merge` status or a later status, or in a status of the canceled category. A move into a canceled status is never refused." }), "issue": IssueId }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "identifier": "BaseNotMerged" }),
  { "$ref":"#/$defs/BaseNotMerged", $defs },
);

export type ClaimsHeld = { readonly "issues": ReadonlyArray<IssueId> } & { readonly [x: string]: Schema.Json };
export const ClaimsHeld = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "issues": Schema.Array(IssueId).annotate({ "description": "The issues of the project that hold a claim." }) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "identifier": "ClaimsHeld" }),
  { "$ref":"#/$defs/ClaimsHeld", $defs },
);

export type Cycle = { readonly "path": ReadonlyArray<IssueId> } & { readonly [x: string]: Schema.Json };
export const Cycle = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "path": Schema.Array(IssueId) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "identifier": "Cycle" }),
  { "$ref":"#/$defs/Cycle", $defs },
);

export type IssueIds = { readonly "count": number, readonly "issues": ReadonlyArray<IssueId> } & { readonly [x: string]: Schema.Json };
export const IssueIds = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "count": Schema.Int.check(Schema.isGreaterThanOrEqualTo(0).annotate({ "expected": "a value greater than or equal to 0" })), "issues": Schema.Array(IssueId).annotate({ "description": "The first 200, by id." }).check(Schema.isMaxLength(200).annotate({ "expected": "a value with a length of at most 200" })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "identifier": "IssueIds" }),
  { "$ref":"#/$defs/IssueIds", $defs },
);

export type MergedBeforeBase = { readonly "issues": ReadonlyArray<IssueId> } & { readonly [x: string]: Schema.Json };
export const MergedBeforeBase = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "issues": Schema.Array(IssueId).annotate({ "description": "The issues that would be at the `merge` status or later while an issue they are stacked on is not merged." }) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "identifier": "MergedBeforeBase" }),
  { "$ref":"#/$defs/MergedBeforeBase", $defs },
);

export type NotClaimed = { readonly "issue": IssueId } & { readonly [x: string]: Schema.Json };
export const NotClaimed = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "issue": IssueId }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "identifier": "NotClaimed" }),
  { "$ref":"#/$defs/NotClaimed", $defs },
);

export type KeyReserved = { readonly "project": ProjectKey } & { readonly [x: string]: Schema.Json };
export const KeyReserved = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "project": ProjectKey }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "identifier": "KeyReserved" }),
  { "$ref":"#/$defs/KeyReserved", $defs },
);

export type RepositoryBound = { readonly "project": ProjectKey } & { readonly [x: string]: Schema.Json };
export const RepositoryBound = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "project": ProjectKey }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "identifier": "RepositoryBound" }),
  { "$ref":"#/$defs/RepositoryBound", $defs },
);

export type WorkflowStatus = { readonly "category": Category, readonly "key": Status, readonly "name": string };
export const WorkflowStatus = app.withJsonSchema(
  checked(Schema.Struct({ "category": Category, "key": Status, "name": Schema.String.annotate({ "description": "The name that people read, such as `In review`." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(32).annotate({ "expected": "a string with at most 32 code points" })) }).annotate({ "identifier": "WorkflowStatus" }), checkWorkflowStatus),
  { "$ref":"#/$defs/WorkflowStatus", $defs },
);

export type Resolved = { readonly "issue": IssueId, readonly "status": Status } & { readonly [x: string]: Schema.Json };
export const Resolved = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "issue": IssueId, "status": Schema.suspend((): Schema.Codec<Status> => Status).annotate({ "description": "The status of the canceled category that the issue is in." }) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "identifier": "Resolved" }),
  { "$ref":"#/$defs/Resolved", $defs },
);

export type UnknownStatus = { readonly "status": Status, readonly "statuses": ReadonlyArray<Status> } & { readonly [x: string]: Schema.Json };
export const UnknownStatus = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "status": Status, "statuses": Schema.Array(Status).annotate({ "description": "The statuses of the project's workflow." }).check(Schema.isMaxLength(20).annotate({ "expected": "a value with a length of at most 20" })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "identifier": "UnknownStatus" }),
  { "$ref":"#/$defs/UnknownStatus", $defs },
);

export type LandedCommit = { readonly "commit": GitCommit, readonly "url"?: string };
export const LandedCommit = app.withJsonSchema(
  checked(Schema.Struct({ "commit": GitCommit, "url": Schema.optionalKey(Schema.String.annotate({ "description": "Forge commit URL for `commit`." }).check(Schema.isMaxCodePoints(2048).annotate({ "expected": "a string with at most 2048 code points" })).check(Schema.isPattern(new globalThis.RegExp("^https:\\/\\/[a-z0-9-]+(\\.[a-z0-9-]+)+(:[0-9]{1,5})?\\/[^\\s@#?]+$", "u")).annotate({ "expected": "a string matching the RegExp ^https:\\/\\/[a-z0-9-]+(\\.[a-z0-9-]+)+(:[0-9]{1,5})?\\/[^\\s@#?]+$" }))) }).annotate({ "identifier": "LandedCommit" }), checkLandedCommit),
  { "$ref":"#/$defs/LandedCommit", $defs },
);

export type ImportedRelation = { readonly "key": SourceKey, readonly "kind": "blocks" | "related" | "duplicate" };
export const ImportedRelation = app.withJsonSchema(
  checked(Schema.Struct({ "key": SourceKey, "kind": Schema.Literals(["blocks", "related", "duplicate"]) }).annotate({ "description": "`issue <kind> key`: a relation from the imported issue to the issue of another key of the same source, as `issue.link` makes it.", "identifier": "ImportedRelation" }), checkImportedRelation),
  { "$ref":"#/$defs/ImportedRelation", $defs },
);

export type Relation = { readonly "category": Category, readonly "direction": "outgoing" | "incoming", readonly "issue": IssueId, readonly "kind": RelationKind, readonly "status": Status, readonly "title": string } & { readonly [x: string]: Schema.Json };
export const Relation = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "category": Category, "direction": Schema.Literals(["outgoing", "incoming"]).annotate({ "description": "`outgoing`: this issue is A in `A <kind> B`. `incoming`: this issue is B." }), "issue": IssueId, "kind": RelationKind, "status": Status, "title": Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(200).annotate({ "expected": "a string with at most 200 code points" })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "identifier": "Relation" }),
  { "$ref":"#/$defs/Relation", $defs },
);

export type NameTaken = { readonly "view": SavedViewId } & { readonly [x: string]: Schema.Json };
export const NameTaken = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "view": SavedViewId }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "identifier": "NameTaken" }),
  { "$ref":"#/$defs/NameTaken", $defs },
);

export type NotificationSink = { readonly "createdAt": Time, readonly "createdBy"?: ActorName, readonly "enabled": boolean, readonly "events": ReadonlyArray<NotificationEvent>, readonly "format": NotificationFormat, readonly "hasSecret": boolean, readonly "id": NotificationSinkId, readonly "name": NotificationSinkName, readonly "project"?: ProjectKey, readonly "updatedAt": Time, readonly "updatedBy"?: ActorName, readonly "urlHost": string } & { readonly [x: string]: Schema.Json };
export const NotificationSink = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "createdAt": Time, "createdBy": Schema.optionalKey(ActorName), "enabled": Schema.Boolean.annotate({ "description": "False when delivery to this sink is paused." }), "events": Schema.Array(NotificationEvent).annotate({ "description": "Events that trigger this sink." }).check(Schema.isMaxLength(4).annotate({ "expected": "a value with a length of at most 4" })), "format": NotificationFormat, "hasSecret": Schema.Boolean.annotate({ "description": "True when an HMAC-SHA256 signing secret is configured." }), "id": NotificationSinkId, "name": NotificationSinkName, "project": Schema.optionalKey(ProjectKey), "updatedAt": Time, "updatedBy": Schema.optionalKey(ActorName), "urlHost": Schema.String.annotate({ "description": "HTTPS host of the configured destination URL (path and query redacted)." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(255).annotate({ "expected": "a string with at most 255 code points" })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "description": "Redacted summary of a configured outgoing notification sink. Destination path, query, tokens, and signing secrets are write-only and never returned.", "identifier": "NotificationSink" }),
  { "$ref":"#/$defs/NotificationSink", $defs },
);

export type SavedView = { readonly "filter": SavedViewFilter, readonly "id": SavedViewId, readonly "name": SavedViewName, readonly "project"?: ProjectKey } & { readonly [x: string]: Schema.Json };
export const SavedView = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "filter": SavedViewFilter, "id": SavedViewId, "name": SavedViewName, "project": Schema.optionalKey(Schema.suspend((): Schema.Codec<ProjectKey> => ProjectKey).annotate({ "description": "The project whose issues the view shows. Absent: every project." })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "description": "A named filter of the web app. It belongs to the data folder, and so to the human.", "identifier": "SavedView" }),
  { "$ref":"#/$defs/SavedView", $defs },
);

export type Change = { readonly "at": string, readonly "author": Actor, readonly "branch"?: string, readonly "commit": CommitHash, readonly "fields": ReadonlyArray<FieldChange>, readonly "issue"?: IssueId, readonly "operation": string, readonly "project": ProjectKey, readonly "reason"?: string, readonly "worktree"?: string } & { readonly [x: string]: Schema.Json };
export const Change = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "at": Schema.String.annotate({ "format": "date-time" }), "author": Actor, "branch": Schema.optionalKey(Schema.String.annotate({ "description": "The git branch of the author's working directory." })), "commit": CommitHash, "fields": Schema.Array(FieldChange).check(Schema.isMaxLength(50).annotate({ "expected": "a value with a length of at most 50" })), "issue": Schema.optionalKey(Schema.suspend((): Schema.Codec<IssueId> => IssueId).annotate({ "description": "The issue changed. Absent for a change to the project itself." })), "operation": Schema.String.annotate({ "description": "Why the change was made: the capability, such as `issue.claim`, or the server's own work: `git.merged` when the ref watcher sees a merge." }).check(Schema.isMaxCodePoints(128).annotate({ "expected": "a string with at most 128 code points" })), "project": ProjectKey, "reason": Schema.optionalKey(Schema.String.annotate({ "description": "The free text of the input's `reason`, or the human's words that an agent gave (`humanWords`)." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(500).annotate({ "expected": "a string with at most 500 code points" }))), "worktree": Schema.optionalKey(Schema.String.annotate({ "description": "The author's worktree." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(4096).annotate({ "expected": "a string with at most 4096 code points" }))) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "description": "One change to one issue, or to one project, in one database commit. A commit that changes several issues gives one change for each, with the same `commit`.", "identifier": "Change" }),
  { "$ref":"#/$defs/Change", $defs },
);

export type Claim = { readonly "branch": string, readonly "holder": Actor, readonly "machine"?: string, readonly "since": string, readonly "worktree": string } & { readonly [x: string]: Schema.Json };
export const Claim = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "branch": Schema.String.annotate({ "description": "The git branch of the holder." }), "holder": Actor, "machine": Schema.optionalKey(Schema.String.annotate({ "description": "Stable id of the client machine that started the claim." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(128).annotate({ "expected": "a string with at most 128 code points" }))), "since": Schema.String.annotate({ "format": "date-time" }), "worktree": Schema.String.annotate({ "description": "The absolute path of the holder's worktree." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(4096).annotate({ "expected": "a string with at most 4096 code points" })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "description": "Who holds the issue, and where the work happens. Ownership matches `(principal, actor.kind, harness, session)` for sessioned agents, or `(principal, actor.kind, actor.name, machine, worktree)` as fallback. One holder per claim; acting from another worktree changes neither `branch`, `machine` nor `worktree`.", "identifier": "Claim" }),
  { "$ref":"#/$defs/Claim", $defs },
);

export type Workflow = { readonly "moves": { readonly "checks"?: Status, readonly "claim": Status, readonly "merge"?: Status, readonly "release": Status, readonly "review": Status }, readonly "statuses": ReadonlyArray<WorkflowStatus> };
export const Workflow = app.withJsonSchema(
  checked(Schema.Struct({ "moves": Schema.Struct({ "checks": Schema.optionalKey(Schema.suspend((): Schema.Codec<Status> => Status).annotate({ "description": "A status of the category backlog, unstarted, started or completed. Optional. Used by the ref watcher: every check of the commit that landed the issue on the default branch passed; a commit with a `.github/workflows/*.{yml,yaml}` workflow that triggers on `push` (or cannot be parsed) waits for a run of GitHub Actions, and one without such a workflow and without checks passes. A status after the `merge` status, so it needs a `merge` move. Without it, an issue stays in the `merge` status until someone moves it." })), "claim": Schema.suspend((): Schema.Codec<Status> => Status).annotate({ "description": "A status of the category started. Used by `issue.claim`." }), "merge": Schema.optionalKey(Schema.suspend((): Schema.Codec<Status> => Status).annotate({ "description": "A status of the category started or completed. Optional. Used by `issue.finish` and the ref watcher: the work is in the default branch. Completed when the project has no step after the merge. Leave it out for a project with no git repository: `issue.finish` then moves to the first completed status where it would move to this one, the ref watcher moves nothing, `issue.advance` fails with `NotAfterMerge`, and an issue counts as merged from the first completed status on." })), "release": Schema.suspend((): Schema.Codec<Status> => Status).annotate({ "description": "A status of the category unstarted. Used by `issue.release`." }), "review": Schema.suspend((): Schema.Codec<Status> => Status).annotate({ "description": "A status of the category started. Used by `issue.finish`: the work is finished and waits for its merge." }) }), "statuses": Schema.Array(WorkflowStatus).annotate({ "description": "In board order, each key once." }).check(Schema.isMinLength(3).annotate({ "expected": "a value with a length of at least 3" })).check(Schema.isMaxLength(20).annotate({ "expected": "a value with a length of at most 20" })) }).annotate({ "description": "A project's statuses, and the status that each move of the server puts an issue in. Each key is once in `statuses` (`DuplicateStatus` otherwise). Each move names a status of the workflow, of the category it requires, the `merge` status is neither the `claim` nor the `review` status, and the `checks` status comes after the `merge` status, which it needs (`InvalidMove` otherwise). `project.create` gives the default.", "default": { "moves": { "checks": "done", "claim": "in-progress", "merge": "merged", "release": "todo", "review": "in-review" }, "statuses": [{ "category": "backlog", "key": "backlog", "name": "Backlog" }, { "category": "unstarted", "key": "todo", "name": "Todo" }, { "category": "started", "key": "in-progress", "name": "In progress" }, { "category": "started", "key": "in-review", "name": "In review" }, { "category": "started", "key": "merged", "name": "Merged" }, { "category": "completed", "key": "done", "name": "Done" }, { "category": "canceled", "key": "canceled", "name": "Canceled" }] }, "identifier": "Workflow" }), checkWorkflow),
  { "$ref":"#/$defs/Workflow", $defs },
);

export type Work = { readonly "branch"?: string, readonly "commits": ReadonlyArray<LandedCommit>, readonly "pullRequest"?: string };
export const Work = app.withJsonSchema(
  checked(Schema.Struct({ "branch": Schema.optionalKey(Schema.String.annotate({ "description": "The branch of the issue's claim, or of its last claim once the claim has ended; else the branch that landed it." })), "commits": Schema.Array(LandedCommit).annotate({ "description": "The commits on the default branch that landed the issue: a branch's tip, or a commit whose `Refs` trailer names it." }), "pullRequest": Schema.optionalKey(Schema.String.annotate({ "description": "Forge pull/merge request URL for `branch`. Absent when the branch is the default branch or no supported remote is bound." }).check(Schema.isMaxCodePoints(2048).annotate({ "expected": "a string with at most 2048 code points" })).check(Schema.isPattern(new globalThis.RegExp("^https:\\/\\/[a-z0-9-]+(\\.[a-z0-9-]+)+(:[0-9]{1,5})?\\/[^\\s@#?]+$", "u")).annotate({ "expected": "a string matching the RegExp ^https:\\/\\/[a-z0-9-]+(\\.[a-z0-9-]+)+(:[0-9]{1,5})?\\/[^\\s@#?]+$" }))) }).annotate({ "description": "Where the issue's work is in git, read from the project's repository or canonical remote: only `issue.get` gives it, and only for an issue with a branch or a landed commit. Links are built from normalized GitHub, GitLab, Forgejo/Gitea, or Bitbucket remotes without contacting the forge.", "identifier": "Work" }), checkWork),
  { "$ref":"#/$defs/Work", $defs },
);

export type ImportedIssue = { readonly "assignee"?: Assignee, readonly "description"?: string, readonly "key": SourceKey, readonly "labels"?: ReadonlyArray<Label>, readonly "links"?: ReadonlyArray<Link>, readonly "priority"?: Priority, readonly "relations"?: ReadonlyArray<ImportedRelation>, readonly "title": string };
export const ImportedIssue = app.withJsonSchema(
  checked(Schema.Struct({ "assignee": Schema.optionalKey(Assignee), "description": Schema.optionalKey(Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(20000).annotate({ "expected": "a string with at most 20000 code points" }))), "key": SourceKey, "labels": Schema.optionalKey(Schema.Array(Label).annotate({ "description": "Replaces every label of the issue." }).check(Schema.isMaxLength(20).annotate({ "expected": "a value with a length of at most 20" }))), "links": Schema.optionalKey(Schema.Array(Link).annotate({ "description": "Replaces every link of the issue." }).check(Schema.isMaxLength(50).annotate({ "expected": "a value with a length of at most 50" }))), "priority": Schema.optionalKey(Priority), "relations": Schema.optionalKey(Schema.Array(ImportedRelation).annotate({ "description": "Replaces every relation from this issue that an import made; a relation made by hand stays." }).check(Schema.isMaxLength(50).annotate({ "expected": "a value with a length of at most 50" }))), "title": Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(200).annotate({ "expected": "a string with at most 200 code points" })) }).annotate({ "description": "One issue of an import. A member that it leaves out leaves that member of the issue as it is.", "identifier": "ImportedIssue" }), checkImportedIssue),
  { "$ref":"#/$defs/ImportedIssue", $defs },
);

export type SavedViews = { readonly "items": ReadonlyArray<SavedView>, readonly "revision": SavedViewRevision } & { readonly [x: string]: Schema.Json };
export const SavedViews = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "items": Schema.Array(SavedView).check(Schema.isMaxLength(100).annotate({ "expected": "a value with a length of at most 100" })), "revision": SavedViewRevision }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "description": "Every saved view, in the order the web app shows them, under `items`, at most 100: every write and every `view.changed` carries the whole list, and 100 views of the longest filter stay under 1 MiB.", "identifier": "SavedViews" }),
  { "$ref":"#/$defs/SavedViews", $defs },
);

export type IssueSummary = { readonly "assignee"?: Assignee, readonly "blockedBy": ReadonlyArray<IssueId>, readonly "category": Category, readonly "claim"?: Claim, readonly "due"?: Date, readonly "id": IssueId, readonly "labels": ReadonlyArray<Label>, readonly "milestone"?: string, readonly "notReady"?: ReadonlyArray<NotReadyReason>, readonly "order": number, readonly "parent"?: IssueId, readonly "priority": Priority, readonly "project": ProjectKey, readonly "ready": boolean, readonly "revision": number, readonly "status": Status, readonly "title": string, readonly "updatedAt": string } & { readonly [x: string]: Schema.Json };
export const IssueSummary = app.withJsonSchema(
  checked(Schema.StructWithRest(Schema.Struct({ "assignee": Schema.optionalKey(Assignee), "blockedBy": Schema.Array(IssueId).annotate({ "description": "The unresolved issues that keep this one from being ready: its blockers, its unresolved children, the blockers of its ancestors, and the issues it is stacked on that give it the reason `stacked`." }), "category": Category, "claim": Schema.optionalKey(Claim), "due": Schema.optionalKey(Date), "id": IssueId, "labels": Schema.Array(Label).check(Schema.isMaxLength(20).annotate({ "expected": "a value with a length of at most 20" })), "milestone": Schema.optionalKey(Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(64).annotate({ "expected": "a string with at most 64 code points" }))), "notReady": Schema.optionalKey(Schema.Array(NotReadyReason).annotate({ "description": "Why the issue is not ready; absent when it is." }).check(Schema.isMaxLength(7).annotate({ "expected": "a value with a length of at most 7" }))), "order": Schema.Number.annotate({ "description": "The position of the issue in lists and boards. Lower comes first." }).check(Schema.isFinite().annotate({ "expected": "a finite number" })), "parent": Schema.optionalKey(IssueId), "priority": Priority, "project": ProjectKey, "ready": Schema.Boolean.annotate({ "description": "Computed, never stored. True when the category is unstarted, nobody holds a claim, every blocker and every child is resolved, no ancestor has an unresolved blocker, every issue it is stacked on is in review and the caller works from its branch, or is merged, and the issue is assigned to nobody or to the caller: the human, or the caller's role. A blocker that cannot be read counts as unresolved." }), "revision": Schema.Number.annotate({ "description": "Grows by one with each change to the issue's own fields, claims and status moves included; relations leave it. `issue.update` takes it." }).check(Schema.isInt().annotate({ "expected": "an integer" })).check(Schema.isGreaterThanOrEqualTo(1).annotate({ "expected": "a value greater than or equal to 1" })), "status": Status, "title": Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(200).annotate({ "expected": "a string with at most 200 code points" })), "updatedAt": Schema.String.annotate({ "format": "date-time" }) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "identifier": "IssueSummary" }), checkIssueSummary),
  { "$ref":"#/$defs/IssueSummary", $defs },
);

export type Held = { readonly "claim": Claim, readonly "issue": IssueId } & { readonly [x: string]: Schema.Json };
export const Held = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "claim": Claim, "issue": IssueId }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "identifier": "Held" }),
  { "$ref":"#/$defs/Held", $defs },
);

export type Project = { readonly "defaultBranch"?: string, readonly "extra"?: Extra, readonly "key": ProjectKey, readonly "name": string, readonly "oldKeys"?: ReadonlyArray<ProjectKey>, readonly "remote"?: RemoteUrl, readonly "repository"?: string, readonly "workflow": Workflow } & { readonly [x: string]: Schema.Json };
export const Project = app.withJsonSchema(
  checked(Schema.StructWithRest(Schema.Struct({ "defaultBranch": Schema.optionalKey(Schema.String.annotate({ "description": "The branch whose commits are merged work." })), "extra": Schema.optionalKey(Extra), "key": ProjectKey, "name": Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(100).annotate({ "expected": "a string with at most 100 code points" })), "oldKeys": Schema.optionalKey(Schema.Array(ProjectKey).annotate({ "description": "Previous keys of this project that still resolve to it." })), "remote": Schema.optionalKey(RemoteUrl), "repository": Schema.optionalKey(Schema.String.annotate({ "description": "The absolute git common directory of the bound repository. Every worktree of it belongs to this project." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(4096).annotate({ "expected": "a string with at most 4096 code points" }))), "workflow": Workflow }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "identifier": "Project" }), checkProject),
  { "$ref":"#/$defs/Project", $defs },
);

export type ProjectWriteResult = { readonly "defaultBranch"?: string, readonly "extra"?: Extra, readonly "key": ProjectKey, readonly "name": string, readonly "oldKeys"?: ReadonlyArray<ProjectKey>, readonly "remote"?: RemoteUrl, readonly "repository"?: string, readonly "takenFrom"?: ProjectKey, readonly "workflow": Workflow } & { readonly [x: string]: Schema.Json };
export const ProjectWriteResult = app.withJsonSchema(
  checked(Schema.StructWithRest(Schema.Struct({ "defaultBranch": Schema.optionalKey(Schema.String.annotate({ "description": "The branch whose commits are merged work." })), "extra": Schema.optionalKey(Extra), "key": ProjectKey, "name": Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(100).annotate({ "expected": "a string with at most 100 code points" })), "oldKeys": Schema.optionalKey(Schema.Array(ProjectKey).annotate({ "description": "Previous keys of this project that still resolve to it." })), "remote": Schema.optionalKey(RemoteUrl), "repository": Schema.optionalKey(Schema.String.annotate({ "description": "The absolute git common directory of the bound repository. Every worktree of it belongs to this project." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(4096).annotate({ "expected": "a string with at most 4096 code points" }))), "takenFrom": Schema.optionalKey(Schema.suspend((): Schema.Codec<ProjectKey> => ProjectKey).annotate({ "description": "When `dangerously-take-key` took the key from another project, that project's current key." })), "workflow": Workflow }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "identifier": "ProjectWriteResult" }), checkProjectWriteResult),
  { "$ref":"#/$defs/ProjectWriteResult", $defs },
);

export type Issue = { readonly "acceptance"?: string, readonly "assignee"?: Assignee, readonly "blockedBy": ReadonlyArray<IssueId>, readonly "category": Category, readonly "children": ReadonlyArray<IssueId>, readonly "claim"?: Claim, readonly "createdAt": string, readonly "createdBy": Actor, readonly "description"?: string, readonly "due"?: Date, readonly "evidence"?: string, readonly "id": IssueId, readonly "labels": ReadonlyArray<Label>, readonly "links": ReadonlyArray<Link>, readonly "milestone"?: string, readonly "notReady"?: ReadonlyArray<NotReadyReason>, readonly "notes": ReadonlyArray<Note>, readonly "order": number, readonly "parent"?: IssueId, readonly "priority": Priority, readonly "project": ProjectKey, readonly "ready": boolean, readonly "relations": ReadonlyArray<Relation>, readonly "revision": number, readonly "source"?: Source, readonly "status": Status, readonly "title": string, readonly "updatedAt": string, readonly "work"?: Work } & { readonly [x: string]: Schema.Json };
export const Issue = app.withJsonSchema(
  checked(Schema.StructWithRest(Schema.Struct({ "acceptance": Schema.optionalKey(Schema.String.annotate({ "description": "The acceptance criteria." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(20000).annotate({ "expected": "a string with at most 20000 code points" }))), "assignee": Schema.optionalKey(Assignee), "blockedBy": Schema.Array(IssueId).annotate({ "description": "The unresolved issues that keep this one from being ready: its blockers, its unresolved children, the blockers of its ancestors, and the issues it is stacked on that give it the reason `stacked`." }), "category": Category, "children": Schema.Array(IssueId), "claim": Schema.optionalKey(Claim), "createdAt": Schema.String.annotate({ "format": "date-time" }), "createdBy": Actor, "description": Schema.optionalKey(Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(20000).annotate({ "expected": "a string with at most 20000 code points" }))), "due": Schema.optionalKey(Date), "evidence": Schema.optionalKey(Schema.String.annotate({ "description": "What was checked, from `issue.finish`." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(20000).annotate({ "expected": "a string with at most 20000 code points" }))), "id": IssueId, "labels": Schema.Array(Label).check(Schema.isMaxLength(20).annotate({ "expected": "a value with a length of at most 20" })), "links": Schema.Array(Link).annotate({ "description": "What the imported issue is about. Empty for an issue made by hand." }).check(Schema.isMaxLength(50).annotate({ "expected": "a value with a length of at most 50" })), "milestone": Schema.optionalKey(Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(64).annotate({ "expected": "a string with at most 64 code points" }))), "notReady": Schema.optionalKey(Schema.Array(NotReadyReason).annotate({ "description": "Why the issue is not ready; absent when it is." }).check(Schema.isMaxLength(7).annotate({ "expected": "a value with a length of at most 7" }))), "notes": Schema.Array(Note).annotate({ "description": "The last 50 notes, oldest first. A note is never changed or removed; `history.query` with `issue` gives every note." }).check(Schema.isMaxLength(50).annotate({ "expected": "a value with a length of at most 50" })), "order": Schema.Number.annotate({ "description": "The position of the issue in lists and boards. Lower comes first." }).check(Schema.isFinite().annotate({ "expected": "a finite number" })), "parent": Schema.optionalKey(IssueId), "priority": Priority, "project": ProjectKey, "ready": Schema.Boolean.annotate({ "description": "Computed, never stored. True when the category is unstarted, nobody holds a claim, every blocker and every child is resolved, no ancestor has an unresolved blocker, every issue it is stacked on is in review and the caller works from its branch, or is merged, and the issue is assigned to nobody or to the caller: the human, or the caller's role. A blocker that cannot be read counts as unresolved." }), "relations": Schema.Array(Relation), "revision": Schema.Number.annotate({ "description": "Grows by one with each change to the issue's own fields, claims and status moves included; relations leave it. `issue.update` takes it." }).check(Schema.isInt().annotate({ "expected": "an integer" })).check(Schema.isGreaterThanOrEqualTo(1).annotate({ "expected": "a value greater than or equal to 1" })), "source": Schema.optionalKey(Source), "status": Status, "title": Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(200).annotate({ "expected": "a string with at most 200 code points" })), "updatedAt": Schema.String.annotate({ "format": "date-time" }), "work": Schema.optionalKey(Work) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "identifier": "Issue" }), checkIssue),
  { "$ref":"#/$defs/Issue", $defs },
);

export type ChangedIssue = { readonly "fields": ReadonlyArray<string>, readonly "issue": IssueSummary } & { readonly [x: string]: Schema.Json };
export const ChangedIssue = app.withJsonSchema(
  checked(Schema.StructWithRest(Schema.Struct({ "fields": Schema.Array(Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(64).annotate({ "expected": "a string with at most 64 code points" }))).annotate({ "description": "The names of the fields that changed." }).check(Schema.isMaxLength(50).annotate({ "expected": "a value with a length of at most 50" })), "issue": IssueSummary }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "identifier": "ChangedIssue" }), checkChangedIssue),
  { "$ref":"#/$defs/ChangedIssue", $defs },
);

export type IssueSummaryAnswer = { readonly "issue": IssueSummary, readonly "leftForHuman"?: true } & { readonly [x: string]: Schema.Json };
export const IssueSummaryAnswer = app.withJsonSchema(
  checked(Schema.StructWithRest(Schema.Struct({ "issue": IssueSummary, "leftForHuman": Schema.optionalKey(Schema.Literal(true).annotate({ "description": "The human's words came with `confidence` below `high`: the call applied none of its fields, its `notes` included; only a note of the words was added." })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "description": "The answer about one issue: its summary, under `issue`.", "identifier": "IssueSummaryAnswer" }), checkIssueSummaryAnswer),
  { "$ref":"#/$defs/IssueSummaryAnswer", $defs },
);

export type IssueAnswer = { readonly "issue": Issue, readonly "leftForHuman"?: true } & { readonly [x: string]: Schema.Json };
export const IssueAnswer = app.withJsonSchema(
  checked(Schema.StructWithRest(Schema.Struct({ "issue": Issue, "leftForHuman": Schema.optionalKey(Schema.Literal(true).annotate({ "description": "The human's words came with `confidence` below `high`: the call applied none of its fields, its `notes` included; only a note of the words was added." })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "description": "The answer about one issue: the issue, with its body, relations and children, under `issue`.", "identifier": "IssueAnswer" }), checkIssueAnswer),
  { "$ref":"#/$defs/IssueAnswer", $defs },
);

export const AuthLoginInput = app.withJsonSchema(
  checked(Schema.Struct({ "label": Schema.optionalKey(Schema.String.annotate({ "description": "Optional label for the personal access token minted for this machine." }).check(Schema.isMaxCodePoints(32).annotate({ "expected": "a string with at most 32 code points" })).check(Schema.isPattern(new globalThis.RegExp("^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "u")).annotate({ "expected": "a string matching the RegExp ^[a-z][a-z0-9]*(-[a-z0-9]+)*$" }))), "no-open": Schema.optionalKey(Schema.Boolean.annotate({ "description": "Print the verification URL and user code without opening a browser.", "default": false })), "token-file": Schema.optionalKey(Schema.String.annotate({ "description": "Save an existing personal or workspace token from this file instead of running device-code login." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(4096).annotate({ "expected": "a string with at most 4096 code points" }))), "url": Schema.String.annotate({ "description": "Hosted Quadratique workspace URL (HTTPS, or loopback HTTP for local testing)." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(2048).annotate({ "expected": "a string with at most 2048 code points" })) }).annotate({ "title": "AuthLoginInput" }), checkAuthLoginInput),
  { "additionalProperties":false,"properties":{"label":{"description":"Optional label for the personal access token minted for this machine.","maxLength":32,"pattern":"^[a-z][a-z0-9]*(-[a-z0-9]+)*$","type":"string"},"no-open":{"default":false,"description":"Print the verification URL and user code without opening a browser.","type":"boolean"},"token-file":{"description":"Save an existing personal or workspace token from this file instead of running device-code login.","maxLength":4096,"minLength":1,"type":"string"},"url":{"description":"Hosted Quadratique workspace URL (HTTPS, or loopback HTTP for local testing).","maxLength":2048,"minLength":1,"type":"string"}},"required":["url"],"title":"AuthLoginInput","type":"object", $defs },
);
export type AuthLoginInput = typeof AuthLoginInput.Type;

export const AuthLoginOutput = app.withJsonSchema(
  Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" })).annotate({ "title": "AuthLogin" }),
  { "title":"AuthLogin","type":"object", $defs },
);
export type AuthLoginOutput = typeof AuthLoginOutput.Type;

export const HistoryQueryInput = app.withJsonSchema(
  checked(Schema.Struct({ "asOf": Schema.optionalKey(AsOf), "cursor": Schema.optionalKey(Schema.String.annotate({ "description": "The `nextCursor` of the previous page of the same listing, else `BadCursor`." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(512).annotate({ "expected": "a string with at most 512 code points" }))), "issue": Schema.optionalKey(IssueId), "limit": Schema.optionalKey(Schema.Number.annotate({ "default": 50 }).check(Schema.isInt().annotate({ "expected": "an integer" })).check(Schema.isGreaterThanOrEqualTo(1).annotate({ "expected": "a value greater than or equal to 1" })).check(Schema.isLessThanOrEqualTo(200).annotate({ "expected": "a value less than or equal to 200" }))), "project": Schema.optionalKey(Schema.suspend((): Schema.Codec<ProjectKey> => ProjectKey).annotate({ "description": "Default: every project." })) }).annotate({ "title": "HistoryQueryInput" }), checkHistoryQueryInput),
  { "additionalProperties":false,"properties":{"asOf":{"$ref":"#/$defs/AsOf"},"cursor":{"description":"The `nextCursor` of the previous page of the same listing, else `BadCursor`.","maxLength":512,"minLength":1,"type":"string"},"issue":{"$ref":"#/$defs/IssueId"},"limit":{"default":50,"maximum":200,"minimum":1,"type":"integer"},"project":{"$ref":"#/$defs/ProjectKey","description":"Default: every project."}},"title":"HistoryQueryInput","type":"object", $defs },
);
export type HistoryQueryInput = typeof HistoryQueryInput.Type;

export const HistoryQueryOutput = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "items": Schema.Array(Change).check(Schema.isMaxLength(200).annotate({ "expected": "a value with a length of at most 200" })), "nextCursor": Schema.optionalKey(Schema.String.annotate({ "description": "Give it as `cursor` to get the next page. Absent on the last page." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(512).annotate({ "expected": "a string with at most 512 code points" }))) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "title": "ChangePage" }),
  { "properties":{"items":{"items":{"$ref":"#/$defs/Change"},"maxItems":200,"type":"array"},"nextCursor":{"description":"Give it as `cursor` to get the next page. Absent on the last page.","maxLength":512,"minLength":1,"type":"string"}},"required":["items"],"title":"ChangePage","type":"object", $defs },
);
export type HistoryQueryOutput = typeof HistoryQueryOutput.Type;

export const FailureBadCursor = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "_tag": Schema.Literal("BadCursor") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "$ref":"#/$defs/BadCursor", $defs },
);
export type FailureBadCursor = typeof FailureBadCursor.Type;

export const FailureNotFound = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "id": Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(64).annotate({ "expected": "a string with at most 64 code points" })), "kind": Schema.Literals(["issue", "project", "view", "session", "notification"]), "_tag": Schema.Literal("NotFound") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "$ref":"#/$defs/NotFound", $defs },
);
export type FailureNotFound = typeof FailureNotFound.Type;

export const FailureUnknownCommit = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "commit": Schema.String.check(Schema.isPattern(new globalThis.RegExp("^[0-9a-f]{7,64}$", "u")).annotate({ "expected": "a string matching the RegExp ^[0-9a-f]{7,64}$" })), "_tag": Schema.Literal("UnknownCommit") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "$ref":"#/$defs/UnknownCommit", $defs },
);
export type FailureUnknownCommit = typeof FailureUnknownCommit.Type;

export const IssueAdvanceInput = app.withJsonSchema(
  checked(Schema.Struct({ "commit": Schema.suspend((): Schema.Codec<GitCommit> => GitCommit).annotate({ "description": "The git commit that was deployed." }), "project": Schema.optionalKey(Schema.suspend((): Schema.Codec<ProjectKey> => ProjectKey).annotate({ "description": "The project. Default: the project bound to the repository of the caller's working directory; with none, the call fails with `NoProject`: give `project`, or bind the repository with `project.create` or `project.update`." })), "reason": Schema.optionalKey(Schema.String.annotate({ "description": "Why the change is made, in free text. It goes in the message of the database commit, after the operation." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(500).annotate({ "expected": "a string with at most 500 code points" }))), "status": Schema.suspend((): Schema.Codec<Status> => Status).annotate({ "description": "The status to move the issues to, after the workflow's `merge` status, such as `deployed`." }) }).annotate({ "title": "IssueAdvanceInput" }), checkIssueAdvanceInput),
  { "additionalProperties":false,"properties":{"commit":{"$ref":"#/$defs/GitCommit","description":"The git commit that was deployed."},"project":{"$ref":"#/$defs/ProjectKey","description":"The project. Default: the project bound to the repository of the caller's working directory; with none, the call fails with `NoProject`: give `project`, or bind the repository with `project.create` or `project.update`."},"reason":{"description":"Why the change is made, in free text. It goes in the message of the database commit, after the operation.","maxLength":500,"minLength":1,"type":"string"},"status":{"$ref":"#/$defs/Status","description":"The status to move the issues to, after the workflow's `merge` status, such as `deployed`."}},"required":["commit","status"],"title":"IssueAdvanceInput","type":"object", $defs },
);
export type IssueAdvanceInput = typeof IssueAdvanceInput.Type;

export const IssueAdvanceOutput = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "left": Schema.suspend((): Schema.Codec<IssueIds> => IssueIds).annotate({ "description": "The unresolved issues before `status`, with a landing in the project, that the call did not move: before the `merge` status, not movable by the caller, or with a landing that `commit` lacks. Empty when every such issue moved." }), "moved": Schema.suspend((): Schema.Codec<IssueIds> => IssueIds).annotate({ "description": "The issues the call moved to `status`." }) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "title": "IssuesAdvanced" }),
  { "properties":{"left":{"$ref":"#/$defs/IssueIds","description":"The unresolved issues before `status`, with a landing in the project, that the call did not move: before the `merge` status, not movable by the caller, or with a landing that `commit` lacks. Empty when every such issue moved."},"moved":{"$ref":"#/$defs/IssueIds","description":"The issues the call moved to `status`."}},"required":["moved","left"],"title":"IssuesAdvanced","type":"object", $defs },
);
export type IssueAdvanceOutput = typeof IssueAdvanceOutput.Type;

export const FailureNoProject = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "_tag": Schema.Literal("NoProject") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "$ref":"#/$defs/NoProject", $defs },
);
export type FailureNoProject = typeof FailureNoProject.Type;

export const FailureNotAfterMerge = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "status": Status, "statuses": Schema.Array(Status).annotate({ "description": "The statuses after the workflow's `merge` status that are not of the canceled category. Empty when the workflow has no `merge` move." }).check(Schema.isMaxLength(20).annotate({ "expected": "a value with a length of at most 20" })), "_tag": Schema.Literal("NotAfterMerge") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"status":{"$ref":"#/$defs/Status"},"statuses":{"description":"The statuses after the workflow's `merge` status that are not of the canceled category. Empty when the workflow has no `merge` move.","items":{"$ref":"#/$defs/Status"},"maxItems":20,"type":"array"}},"required":["status","statuses"],"type":"object", $defs },
);
export type FailureNotAfterMerge = typeof FailureNotAfterMerge.Type;

export const FailureNotInRepository = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "commit": GitCommit, "_tag": Schema.Literal("NotInRepository") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"commit":{"$ref":"#/$defs/GitCommit"}},"required":["commit"],"type":"object", $defs },
);
export type FailureNotInRepository = typeof FailureNotInRepository.Type;

export const FailureNotOnDefaultBranch = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "commit": GitCommit, "_tag": Schema.Literal("NotOnDefaultBranch") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"commit":{"$ref":"#/$defs/GitCommit"}},"required":["commit"],"type":"object", $defs },
);
export type FailureNotOnDefaultBranch = typeof FailureNotOnDefaultBranch.Type;

export const FailureRepositoryChanged = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "project": ProjectKey, "_tag": Schema.Literal("RepositoryChanged") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"project":{"$ref":"#/$defs/ProjectKey"}},"required":["project"],"type":"object", $defs },
);
export type FailureRepositoryChanged = typeof FailureRepositoryChanged.Type;

export const FailureScanFailed = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "problem": Schema.String.annotate({ "description": "What git or the store answered." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(500).annotate({ "expected": "a string with at most 500 code points" })), "_tag": Schema.Literal("ScanFailed") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"problem":{"description":"What git or the store answered.","maxLength":500,"minLength":1,"type":"string"}},"required":["problem"],"type":"object", $defs },
);
export type FailureScanFailed = typeof FailureScanFailed.Type;

export const FailureUnknownStatus = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "status": Status, "statuses": Schema.Array(Status).annotate({ "description": "The statuses of the project's workflow." }).check(Schema.isMaxLength(20).annotate({ "expected": "a value with a length of at most 20" })), "_tag": Schema.Literal("UnknownStatus") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "$ref":"#/$defs/UnknownStatus", $defs },
);
export type FailureUnknownStatus = typeof FailureUnknownStatus.Type;

export const IssueClaimInput = app.withJsonSchema(
  checked(Schema.Struct({ "issue": IssueId, "worktree": Schema.optionalKey(Schema.String.annotate({ "description": "The worktree to work in, when not the caller's folder; later calls act from it." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(4096).annotate({ "expected": "a string with at most 4096 code points" })).check(Schema.isPattern(new globalThis.RegExp("^\\/", "u")).annotate({ "expected": "a string matching the RegExp ^\\/" }))) }).annotate({ "title": "IssueClaimInput" }), checkIssueClaimInput),
  { "additionalProperties":false,"properties":{"issue":{"$ref":"#/$defs/IssueId"},"worktree":{"description":"The worktree to work in, when not the caller's folder; later calls act from it.","maxLength":4096,"minLength":1,"pattern":"^/","type":"string"}},"required":["issue"],"title":"IssueClaimInput","type":"object", $defs },
);
export type IssueClaimInput = typeof IssueClaimInput.Type;

export const FailureBaseNotMerged = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "bases": Schema.Array(IssueId).annotate({ "description": "The issues it is stacked on that are not merged: not in the workflow's `merge` status or a later status, or in a status of the canceled category. A move into a canceled status is never refused." }), "issue": IssueId, "_tag": Schema.Literal("BaseNotMerged") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "$ref":"#/$defs/BaseNotMerged", $defs },
);
export type FailureBaseNotMerged = typeof FailureBaseNotMerged.Type;

export const FailureHeld = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "claim": Claim, "issue": IssueId, "_tag": Schema.Literal("Held") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "$ref":"#/$defs/Held", $defs },
);
export type FailureHeld = typeof FailureHeld.Type;

export const FailureNoWorkingCopy = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "_tag": Schema.Literal("NoWorkingCopy") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "$ref":"#/$defs/NoWorkingCopy", $defs },
);
export type FailureNoWorkingCopy = typeof FailureNoWorkingCopy.Type;

export const FailureNotReady = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "blockers": Schema.Array(IssueId), "category": Category, "issue": IssueId, "reasons": Schema.Array(Schema.Literals(["category", "blocked", "children", "stacked", "assigned"])).annotate({ "description": "`category`: the status is not of the unstarted category. `blocked`: an issue in `blockers` is unresolved. `children`: a child is unresolved. `stacked`: an issue in `blockers` that it is stacked on is before review or canceled, or the caller's branch does not contain its branch. `assigned`: the issue is assigned, and not to the caller: the human, or the caller's role." }).check(Schema.isMaxLength(5).annotate({ "expected": "a value with a length of at most 5" })), "status": Status, "_tag": Schema.Literal("NotReady") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"blockers":{"items":{"$ref":"#/$defs/IssueId"},"type":"array"},"category":{"$ref":"#/$defs/Category"},"issue":{"$ref":"#/$defs/IssueId"},"reasons":{"description":"`category`: the status is not of the unstarted category. `blocked`: an issue in `blockers` is unresolved. `children`: a child is unresolved. `stacked`: an issue in `blockers` that it is stacked on is before review or canceled, or the caller's branch does not contain its branch. `assigned`: the issue is assigned, and not to the caller: the human, or the caller's role.","items":{"enum":["category","blocked","children","stacked","assigned"],"type":"string"},"maxItems":5,"type":"array"},"status":{"$ref":"#/$defs/Status"}},"required":["issue","status","category","reasons","blockers"],"type":"object", $defs },
);
export type FailureNotReady = typeof FailureNotReady.Type;

export const IssueCreateInput = app.withJsonSchema(
  checked(Schema.Struct({ "acceptance": Schema.String.annotate({ "description": "The acceptance criteria: when the issue is done." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(20000).annotate({ "expected": "a string with at most 20000 code points" })).check(Schema.isPattern(new globalThis.RegExp("\\S", "u")).annotate({ "expected": "a string matching the RegExp \\S" })), "assignee": Schema.optionalKey(Assignee), "description": Schema.optionalKey(Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(20000).annotate({ "expected": "a string with at most 20000 code points" }))), "discoveredFrom": Schema.optionalKey(Schema.suspend((): Schema.Codec<IssueId> => IssueId).annotate({ "description": "The issue during whose work this one was found. Adds the relation `discovered-from`, a record that changes nothing else." })), "due": Schema.optionalKey(Date), "key": Schema.optionalKey(Schema.String.annotate({ "description": "A key that the client chooses, unique to this issue." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(128).annotate({ "expected": "a string with at most 128 code points" }))), "labels": Schema.optionalKey(Schema.Array(Label).check(Schema.isMaxLength(20).annotate({ "expected": "a value with a length of at most 20" }))), "milestone": Schema.optionalKey(Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(64).annotate({ "expected": "a string with at most 64 code points" }))), "notes": Schema.optionalKey(Schema.String.annotate({ "description": "The first note, by the caller." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(20000).annotate({ "expected": "a string with at most 20000 code points" }))), "parent": Schema.optionalKey(IssueId), "priority": Schema.optionalKey(Schema.suspend((): Schema.Codec<Priority> => Priority).annotate({ "default": 0 })), "project": Schema.optionalKey(Schema.suspend((): Schema.Codec<ProjectKey> => ProjectKey).annotate({ "description": "The project. Default: the project bound to the repository of the caller's working directory; with none, the call fails with `NoProject`: give `project`, or bind the repository with `project.create` or `project.update`." })), "stackedOn": Schema.optionalKey(Schema.suspend((): Schema.Codec<IssueId> => IssueId).annotate({ "description": "The issue whose branch this one's branch starts from. Adds the relation `stacked-on`, as `issue.link` does: a loop of waits fails with `Cycle`, and a `status` at the `merge` status or later fails with `BaseNotMerged` while that issue is not merged." })), "status": Schema.optionalKey(Schema.suspend((): Schema.Codec<Status> => Status).annotate({ "description": "A status of the project's workflow, else `UnknownStatus`. Default: its first status of the unstarted category." })), "title": Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(200).annotate({ "expected": "a string with at most 200 code points" })) }).annotate({ "title": "IssueCreateInput" }), checkIssueCreateInput),
  { "additionalProperties":false,"properties":{"acceptance":{"description":"The acceptance criteria: when the issue is done.","maxLength":20000,"minLength":1,"pattern":"\\S","type":"string"},"assignee":{"$ref":"#/$defs/Assignee"},"description":{"maxLength":20000,"minLength":1,"type":"string"},"discoveredFrom":{"$ref":"#/$defs/IssueId","description":"The issue during whose work this one was found. Adds the relation `discovered-from`, a record that changes nothing else."},"due":{"$ref":"#/$defs/Date"},"key":{"description":"A key that the client chooses, unique to this issue.","maxLength":128,"minLength":1,"type":"string"},"labels":{"items":{"$ref":"#/$defs/Label"},"maxItems":20,"type":"array"},"milestone":{"maxLength":64,"minLength":1,"type":"string"},"notes":{"description":"The first note, by the caller.","maxLength":20000,"minLength":1,"type":"string"},"parent":{"$ref":"#/$defs/IssueId"},"priority":{"$ref":"#/$defs/Priority","default":0},"project":{"$ref":"#/$defs/ProjectKey","description":"The project. Default: the project bound to the repository of the caller's working directory; with none, the call fails with `NoProject`: give `project`, or bind the repository with `project.create` or `project.update`."},"stackedOn":{"$ref":"#/$defs/IssueId","description":"The issue whose branch this one's branch starts from. Adds the relation `stacked-on`, as `issue.link` does: a loop of waits fails with `Cycle`, and a `status` at the `merge` status or later fails with `BaseNotMerged` while that issue is not merged."},"status":{"$ref":"#/$defs/Status","description":"A status of the project's workflow, else `UnknownStatus`. Default: its first status of the unstarted category."},"title":{"maxLength":200,"minLength":1,"type":"string"}},"required":["title","acceptance"],"title":"IssueCreateInput","type":"object", $defs },
);
export type IssueCreateInput = typeof IssueCreateInput.Type;

export const IssueCreateOutput = app.withJsonSchema(
  checked(Schema.StructWithRest(Schema.Struct({ "created": Schema.Boolean.annotate({ "description": "False when `key` matched an earlier call." }), "issue": IssueSummary }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "title": "IssueCreated" }), checkIssueCreateOutput),
  { "properties":{"created":{"description":"False when `key` matched an earlier call.","type":"boolean"},"issue":{"$ref":"#/$defs/IssueSummary"}},"required":["issue","created"],"title":"IssueCreated","type":"object", $defs },
);
export type IssueCreateOutput = typeof IssueCreateOutput.Type;

export const FailureCycle = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "path": Schema.Array(IssueId), "_tag": Schema.Literal("Cycle") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "$ref":"#/$defs/Cycle", $defs },
);
export type FailureCycle = typeof FailureCycle.Type;

export const FailureKeyConflict = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "issue": IssueId, "_tag": Schema.Literal("KeyConflict") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"issue":{"$ref":"#/$defs/IssueId"}},"required":["issue"],"type":"object", $defs },
);
export type FailureKeyConflict = typeof FailureKeyConflict.Type;

export const IssueFinishInput = app.withJsonSchema(
  checked(Schema.Struct({ "confidence": Schema.optionalKey(Schema.Literals(["high", "medium", "low"]).annotate({ "description": "`high` only when the words clearly authorize the move without interpretation; otherwise ask the human." })), "evidence": Schema.String.annotate({ "description": "What was checked, and how: commands, results, links." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(20000).annotate({ "expected": "a string with at most 20000 code points" })), "humanWords": Schema.optionalKey(Schema.String.annotate({ "description": "What the human said to you in this session about this issue, quoted. Needs `confidence`." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(400).annotate({ "expected": "a string with at most 400 code points" })).check(Schema.isPattern(new globalThis.RegExp("[^\\s\\u200B-\\u200D\\u2060\\uFEFF]", "u")).annotate({ "expected": "a string matching the RegExp [^\\s\\u200B-\\u200D\\u2060\\uFEFF]" }))), "issue": IssueId }).annotate({ "title": "IssueFinishInput" }), checkIssueFinishInput),
  { "additionalProperties":false,"properties":{"confidence":{"description":"`high` only when the words clearly authorize the move without interpretation; otherwise ask the human.","enum":["high","medium","low"],"type":"string"},"evidence":{"description":"What was checked, and how: commands, results, links.","maxLength":20000,"minLength":1,"type":"string"},"humanWords":{"description":"What the human said to you in this session about this issue, quoted. Needs `confidence`.","maxLength":400,"minLength":1,"pattern":"[^\\s\\u200B-\\u200D\\u2060\\uFEFF]","type":"string"},"issue":{"$ref":"#/$defs/IssueId"}},"required":["issue","evidence"],"title":"IssueFinishInput","type":"object", $defs },
);
export type IssueFinishInput = typeof IssueFinishInput.Type;

export const FailureHumanOnly = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "_tag": Schema.Literal("HumanOnly") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "$ref":"#/$defs/HumanOnly", $defs },
);
export type FailureHumanOnly = typeof FailureHumanOnly.Type;

export const FailureNotClaimed = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "issue": IssueId, "_tag": Schema.Literal("NotClaimed") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "$ref":"#/$defs/NotClaimed", $defs },
);
export type FailureNotClaimed = typeof FailureNotClaimed.Type;

export const FailureResolved = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "issue": IssueId, "status": Schema.suspend((): Schema.Codec<Status> => Status).annotate({ "description": "The status of the canceled category that the issue is in." }), "_tag": Schema.Literal("Resolved") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "$ref":"#/$defs/Resolved", $defs },
);
export type FailureResolved = typeof FailureResolved.Type;

export const IssueGetInput = app.withJsonSchema(
  checked(Schema.Struct({ "asOf": Schema.optionalKey(AsOf), "issue": IssueId }).annotate({ "title": "IssueGetInput" }), checkIssueGetInput),
  { "additionalProperties":false,"properties":{"asOf":{"$ref":"#/$defs/AsOf"},"issue":{"$ref":"#/$defs/IssueId"}},"required":["issue"],"title":"IssueGetInput","type":"object", $defs },
);
export type IssueGetInput = typeof IssueGetInput.Type;

export const IssueImportInput = app.withJsonSchema(
  checked(Schema.Struct({ "complete": Schema.optionalKey(Schema.Boolean.annotate({ "description": "The import holds every issue of the source for the project, so an issue it lacks is gone.", "default": true })), "issues": Schema.Array(ImportedIssue).annotate({ "description": "Every issue of the source." }).check(Schema.isMaxLength(2000).annotate({ "expected": "a value with a length of at most 2000" })), "project": Schema.optionalKey(Schema.suspend((): Schema.Codec<ProjectKey> => ProjectKey).annotate({ "description": "The project. Default: the project bound to the repository of the caller's working directory; with none, the call fails with `NoProject`: give `project`, or bind the repository with `project.create` or `project.update`." })), "source": SourceName }).annotate({ "title": "IssueImportInput" }), checkIssueImportInput),
  { "additionalProperties":false,"properties":{"complete":{"default":true,"description":"The import holds every issue of the source for the project, so an issue it lacks is gone.","type":"boolean"},"issues":{"description":"Every issue of the source.","items":{"$ref":"#/$defs/ImportedIssue"},"maxItems":2000,"type":"array"},"project":{"$ref":"#/$defs/ProjectKey","description":"The project. Default: the project bound to the repository of the caller's working directory; with none, the call fails with `NoProject`: give `project`, or bind the repository with `project.create` or `project.update`."},"source":{"$ref":"#/$defs/SourceName"}},"required":["source","issues"],"title":"IssueImportInput","type":"object", $defs },
);
export type IssueImportInput = typeof IssueImportInput.Type;

export const IssueImportOutput = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "created": IssueIds, "finished": IssueIds, "left": Schema.suspend((): Schema.Codec<IssueIds> => IssueIds).annotate({ "description": "The issues of the source that the import itself did not change: of issues in the import, unchanged or canceled; of issues the complete import lacks, those it could not finish because an issue they are stacked on is not merged. A move that a released held landing makes in the same write does not take an issue out of this list." }), "reopened": IssueIds, "updated": IssueIds }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "title": "IssuesImported" }),
  { "properties":{"created":{"$ref":"#/$defs/IssueIds"},"finished":{"$ref":"#/$defs/IssueIds"},"left":{"$ref":"#/$defs/IssueIds","description":"The issues of the source that the import itself did not change: of issues in the import, unchanged or canceled; of issues the complete import lacks, those it could not finish because an issue they are stacked on is not merged. A move that a released held landing makes in the same write does not take an issue out of this list."},"reopened":{"$ref":"#/$defs/IssueIds"},"updated":{"$ref":"#/$defs/IssueIds"}},"required":["created","updated","reopened","finished","left"],"title":"IssuesImported","type":"object", $defs },
);
export type IssueImportOutput = typeof IssueImportOutput.Type;

export const FailureDuplicateKey = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "key": SourceKey, "_tag": Schema.Literal("DuplicateKey") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"key":{"$ref":"#/$defs/SourceKey"}},"required":["key"],"type":"object", $defs },
);
export type FailureDuplicateKey = typeof FailureDuplicateKey.Type;

export const FailureNoCompletedStatus = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "project": ProjectKey, "_tag": Schema.Literal("NoCompletedStatus") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"project":{"$ref":"#/$defs/ProjectKey"}},"required":["project"],"type":"object", $defs },
);
export type FailureNoCompletedStatus = typeof FailureNoCompletedStatus.Type;

export const FailureSelfLink = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "key": SourceKey, "_tag": Schema.Literal("SelfLink") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"key":{"$ref":"#/$defs/SourceKey"}},"required":["key"],"type":"object", $defs },
);
export type FailureSelfLink = typeof FailureSelfLink.Type;

export const FailureTooManyRelations = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "limit": Schema.Int.check(Schema.isGreaterThanOrEqualTo(1).annotate({ "expected": "a value greater than or equal to 1" })), "_tag": Schema.Literal("TooManyRelations") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"limit":{"minimum":1,"type":"integer"}},"required":["limit"],"type":"object", $defs },
);
export type FailureTooManyRelations = typeof FailureTooManyRelations.Type;

export const FailureUnknownKey = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "key": SourceKey, "_tag": Schema.Literal("UnknownKey") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"key":{"$ref":"#/$defs/SourceKey"}},"required":["key"],"type":"object", $defs },
);
export type FailureUnknownKey = typeof FailureUnknownKey.Type;

export const IssueLinkInput = app.withJsonSchema(
  checked(Schema.Struct({ "issue": IssueId, "kind": RelationKind, "remove": Schema.optionalKey(Schema.Boolean.annotate({ "default": false })), "target": IssueId }).annotate({ "title": "IssueLinkInput" }), checkIssueLinkInput),
  { "additionalProperties":false,"properties":{"issue":{"$ref":"#/$defs/IssueId"},"kind":{"$ref":"#/$defs/RelationKind"},"remove":{"default":false,"type":"boolean"},"target":{"$ref":"#/$defs/IssueId"}},"required":["issue","kind","target"],"title":"IssueLinkInput","type":"object", $defs },
);
export type IssueLinkInput = typeof IssueLinkInput.Type;

export const IssueLinkOutput = app.withJsonSchema(
  checked(Schema.StructWithRest(Schema.Struct({ "issue": IssueSummary, "relations": Schema.Array(Relation) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "title": "IssueRelations" }), checkIssueLinkOutput),
  { "properties":{"issue":{"$ref":"#/$defs/IssueSummary"},"relations":{"items":{"$ref":"#/$defs/Relation"},"type":"array"}},"required":["issue","relations"],"title":"IssueRelations","type":"object", $defs },
);
export type IssueLinkOutput = typeof IssueLinkOutput.Type;

export const FailureSelfLink2 = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "_tag": Schema.Literal("SelfLink") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "type":"object", $defs },
);
export type FailureSelfLink2 = typeof FailureSelfLink2.Type;

export const IssueListInput = app.withJsonSchema(
  checked(Schema.Struct({ "asOf": Schema.optionalKey(AsOf), "assignee": Schema.optionalKey(Assignee), "claim": Schema.optionalKey(Schema.Literals(["mine", "any", "none"]).annotate({ "description": "`mine`: held by the caller's session (an agent's `harness` and `session`), or by its name in its worktree. `any`: claimed by anyone. `none`: unclaimed." })), "cursor": Schema.optionalKey(Schema.String.annotate({ "description": "The `nextCursor` of the previous page of the same listing, else `BadCursor`." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(512).annotate({ "expected": "a string with at most 512 code points" }))), "limit": Schema.optionalKey(Schema.Number.annotate({ "default": 50 }).check(Schema.isInt().annotate({ "expected": "an integer" })).check(Schema.isGreaterThanOrEqualTo(1).annotate({ "expected": "a value greater than or equal to 1" })).check(Schema.isLessThanOrEqualTo(200).annotate({ "expected": "a value less than or equal to 200" }))), "milestone": Schema.optionalKey(Schema.String.annotate({ "description": "Only issues with this milestone." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(64).annotate({ "expected": "a string with at most 64 code points" }))), "ready": Schema.optionalKey(Schema.Boolean.annotate({ "description": "`ready` is computed for the caller, never stored, so it is not a field of `where`: the server reads the issues that match the other filters and keeps those whose `ready` has this value." })), "source": Schema.optionalKey(Schema.suspend((): Schema.Codec<SourceName> => SourceName).annotate({ "description": "Only issues imported from this source." })), "text": Schema.optionalKey(Schema.String.annotate({ "description": "Words that the title or the description contains." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(200).annotate({ "expected": "a string with at most 200 code points" }))), "where": Schema.optionalKey(Schema.Array(Schema.Union([Schema.StructWithRest(Schema.Struct({ "field": Schema.Literal("category"), "op": Schema.Literals(["=", "!="]), "values": Schema.Array(Category).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]), Schema.StructWithRest(Schema.Struct({ "field": Schema.Literal("id"), "op": Schema.Literals(["=", "!="]), "values": Schema.Array(IssueId).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]), Schema.StructWithRest(Schema.Struct({ "field": Schema.Literal("labels"), "op": Schema.Literals(["=", "!="]), "values": Schema.Array(Label).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]), Schema.StructWithRest(Schema.Struct({ "field": Schema.Literal("order"), "op": Schema.Literals(["=", "!="]), "values": Schema.Array(Schema.Number.annotate({ "description": "The position of the issue in lists and boards. Lower comes first." }).check(Schema.isFinite().annotate({ "expected": "a finite number" }))).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]), Schema.StructWithRest(Schema.Struct({ "field": Schema.Literal("parent"), "op": Schema.Literals(["=", "!="]), "values": Schema.Array(IssueId).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]), Schema.StructWithRest(Schema.Struct({ "field": Schema.Literal("priority"), "op": Schema.Literals(["=", "!="]), "values": Schema.Array(Priority).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]), Schema.StructWithRest(Schema.Struct({ "field": Schema.Literal("project"), "op": Schema.Literals(["=", "!="]), "values": Schema.Array(ProjectKey).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]), Schema.StructWithRest(Schema.Struct({ "field": Schema.Literal("revision"), "op": Schema.Literals(["=", "!="]), "values": Schema.Array(Schema.Number.annotate({ "description": "Grows by one with each change to the issue's own fields, claims and status moves included; relations leave it. `issue.update` takes it." }).check(Schema.isInt().annotate({ "expected": "an integer" })).check(Schema.isGreaterThanOrEqualTo(1).annotate({ "expected": "a value greater than or equal to 1" }))).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]), Schema.StructWithRest(Schema.Struct({ "field": Schema.Literal("status"), "op": Schema.Literals(["=", "!="]), "values": Schema.Array(Status).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]), Schema.StructWithRest(Schema.Struct({ "field": Schema.Literal("title"), "op": Schema.Literals(["=", "!="]), "values": Schema.Array(Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(200).annotate({ "expected": "a string with at most 200 code points" }))).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]), Schema.StructWithRest(Schema.Struct({ "field": Schema.Literal("updatedAt"), "op": Schema.Literals(["=", "!="]), "values": Schema.Array(Schema.String.annotate({ "format": "date-time" })).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))])])).annotate({ "description": "Each filter keeps the items whose field is or contains one of the values (op =), or none of the values (op !=)." }).check(Schema.isMaxLength(500).annotate({ "expected": "a value with a length of at most 500" }))) }).annotate({ "title": "IssueListInput" }), checkIssueListInput),
  { "additionalProperties":false,"properties":{"asOf":{"$ref":"#/$defs/AsOf"},"assignee":{"$ref":"#/$defs/Assignee"},"claim":{"description":"`mine`: held by the caller's session (an agent's `harness` and `session`), or by its name in its worktree. `any`: claimed by anyone. `none`: unclaimed.","enum":["mine","any","none"],"type":"string"},"cursor":{"description":"The `nextCursor` of the previous page of the same listing, else `BadCursor`.","maxLength":512,"minLength":1,"type":"string"},"limit":{"default":50,"maximum":200,"minimum":1,"type":"integer"},"milestone":{"description":"Only issues with this milestone.","maxLength":64,"minLength":1,"type":"string"},"ready":{"description":"`ready` is computed for the caller, never stored, so it is not a field of `where`: the server reads the issues that match the other filters and keeps those whose `ready` has this value.","type":"boolean"},"source":{"$ref":"#/$defs/SourceName","description":"Only issues imported from this source."},"text":{"description":"Words that the title or the description contains.","maxLength":200,"minLength":1,"type":"string"},"where":{"description":"Each filter keeps the items whose field is or contains one of the values (op =), or none of the values (op !=).","items":{"anyOf":[{"properties":{"field":{"const":"category"},"op":{"enum":["=","!="]},"values":{"items":{"$ref":"#/$defs/Category"},"minItems":1,"type":"array"}},"required":["field","op","values"],"type":"object"},{"properties":{"field":{"const":"id"},"op":{"enum":["=","!="]},"values":{"items":{"$ref":"#/$defs/IssueId"},"minItems":1,"type":"array"}},"required":["field","op","values"],"type":"object"},{"properties":{"field":{"const":"labels"},"op":{"enum":["=","!="]},"values":{"items":{"$ref":"#/$defs/Label"},"minItems":1,"type":"array"}},"required":["field","op","values"],"type":"object"},{"properties":{"field":{"const":"order"},"op":{"enum":["=","!="]},"values":{"items":{"description":"The position of the issue in lists and boards. Lower comes first.","type":"number"},"minItems":1,"type":"array"}},"required":["field","op","values"],"type":"object"},{"properties":{"field":{"const":"parent"},"op":{"enum":["=","!="]},"values":{"items":{"$ref":"#/$defs/IssueId"},"minItems":1,"type":"array"}},"required":["field","op","values"],"type":"object"},{"properties":{"field":{"const":"priority"},"op":{"enum":["=","!="]},"values":{"items":{"$ref":"#/$defs/Priority"},"minItems":1,"type":"array"}},"required":["field","op","values"],"type":"object"},{"properties":{"field":{"const":"project"},"op":{"enum":["=","!="]},"values":{"items":{"$ref":"#/$defs/ProjectKey"},"minItems":1,"type":"array"}},"required":["field","op","values"],"type":"object"},{"properties":{"field":{"const":"revision"},"op":{"enum":["=","!="]},"values":{"items":{"description":"Grows by one with each change to the issue's own fields, claims and status moves included; relations leave it. `issue.update` takes it.","minimum":1,"type":"integer"},"minItems":1,"type":"array"}},"required":["field","op","values"],"type":"object"},{"properties":{"field":{"const":"status"},"op":{"enum":["=","!="]},"values":{"items":{"$ref":"#/$defs/Status"},"minItems":1,"type":"array"}},"required":["field","op","values"],"type":"object"},{"properties":{"field":{"const":"title"},"op":{"enum":["=","!="]},"values":{"items":{"maxLength":200,"minLength":1,"type":"string"},"minItems":1,"type":"array"}},"required":["field","op","values"],"type":"object"},{"properties":{"field":{"const":"updatedAt"},"op":{"enum":["=","!="]},"values":{"items":{"format":"date-time","type":"string"},"minItems":1,"type":"array"}},"required":["field","op","values"],"type":"object"}]},"maxItems":500,"type":"array"}},"title":"IssueListInput","type":"object", $defs },
);
export type IssueListInput = typeof IssueListInput.Type;

export const IssueListOutput = app.withJsonSchema(
  checked(Schema.StructWithRest(Schema.Struct({ "items": Schema.Array(IssueSummary).check(Schema.isMaxLength(200).annotate({ "expected": "a value with a length of at most 200" })), "nextCursor": Schema.optionalKey(Schema.String.annotate({ "description": "Give it as `cursor` to get the next page. Absent on the last page." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(512).annotate({ "expected": "a string with at most 512 code points" }))) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "title": "IssueSummaryPage" }), checkIssueListOutput),
  { "properties":{"items":{"items":{"$ref":"#/$defs/IssueSummary"},"maxItems":200,"type":"array"},"nextCursor":{"description":"Give it as `cursor` to get the next page. Absent on the last page.","maxLength":512,"minLength":1,"type":"string"}},"required":["items"],"title":"IssueSummaryPage","type":"object", $defs },
);
export type IssueListOutput = typeof IssueListOutput.Type;

export const IssueReadyInput = app.withJsonSchema(
  checked(Schema.Struct({ "labels": Schema.optionalKey(Schema.Array(Label).annotate({ "description": "Only issues with every one of these labels." }).check(Schema.isMaxLength(10).annotate({ "expected": "a value with a length of at most 10" }))), "limit": Schema.optionalKey(Schema.Number.annotate({ "default": 5 }).check(Schema.isInt().annotate({ "expected": "an integer" })).check(Schema.isGreaterThanOrEqualTo(1).annotate({ "expected": "a value greater than or equal to 1" })).check(Schema.isLessThanOrEqualTo(50).annotate({ "expected": "a value less than or equal to 50" }))), "project": Schema.optionalKey(Schema.suspend((): Schema.Codec<ProjectKey> => ProjectKey).annotate({ "description": "The project. Default: the project bound to the repository of the caller's working directory; with none, the call fails with `NoProject`: give `project`, or bind the repository with `project.create` or `project.update`." })) }).annotate({ "title": "IssueReadyInput" }), checkIssueReadyInput),
  { "additionalProperties":false,"properties":{"labels":{"description":"Only issues with every one of these labels.","items":{"$ref":"#/$defs/Label"},"maxItems":10,"type":"array"},"limit":{"default":5,"maximum":50,"minimum":1,"type":"integer"},"project":{"$ref":"#/$defs/ProjectKey","description":"The project. Default: the project bound to the repository of the caller's working directory; with none, the call fails with `NoProject`: give `project`, or bind the repository with `project.create` or `project.update`."}},"title":"IssueReadyInput","type":"object", $defs },
);
export type IssueReadyInput = typeof IssueReadyInput.Type;

export const IssueReadyOutput = app.withJsonSchema(
  checked(Schema.StructWithRest(Schema.Struct({ "items": Schema.Array(IssueSummary).check(Schema.isMaxLength(50).annotate({ "expected": "a value with a length of at most 50" })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "title": "ReadyIssues" }), checkIssueReadyOutput),
  { "properties":{"items":{"items":{"$ref":"#/$defs/IssueSummary"},"maxItems":50,"type":"array"}},"required":["items"],"title":"ReadyIssues","type":"object", $defs },
);
export type IssueReadyOutput = typeof IssueReadyOutput.Type;

export const IssueReleaseInput = app.withJsonSchema(
  checked(Schema.Struct({ "confidence": Schema.optionalKey(Schema.Literals(["high", "medium", "low"]).annotate({ "description": "`high` only when the words clearly authorize the move without interpretation; otherwise ask the human." })), "humanWords": Schema.optionalKey(Schema.String.annotate({ "description": "What the human said to you in this session about this issue, quoted. Needs `confidence`." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(400).annotate({ "expected": "a string with at most 400 code points" })).check(Schema.isPattern(new globalThis.RegExp("[^\\s\\u200B-\\u200D\\u2060\\uFEFF]", "u")).annotate({ "expected": "a string matching the RegExp [^\\s\\u200B-\\u200D\\u2060\\uFEFF]" }))), "issue": IssueId, "reason": Schema.optionalKey(Schema.String.annotate({ "description": "Why the change is made, in free text. It goes in the message of the database commit, after the operation." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(500).annotate({ "expected": "a string with at most 500 code points" }))) }).annotate({ "title": "IssueReleaseInput" }), checkIssueReleaseInput),
  { "additionalProperties":false,"properties":{"confidence":{"description":"`high` only when the words clearly authorize the move without interpretation; otherwise ask the human.","enum":["high","medium","low"],"type":"string"},"humanWords":{"description":"What the human said to you in this session about this issue, quoted. Needs `confidence`.","maxLength":400,"minLength":1,"pattern":"[^\\s\\u200B-\\u200D\\u2060\\uFEFF]","type":"string"},"issue":{"$ref":"#/$defs/IssueId"},"reason":{"description":"Why the change is made, in free text. It goes in the message of the database commit, after the operation.","maxLength":500,"minLength":1,"type":"string"}},"required":["issue"],"title":"IssueReleaseInput","type":"object", $defs },
);
export type IssueReleaseInput = typeof IssueReleaseInput.Type;

export const IssueUpdateInput = app.withJsonSchema(
  checked(Schema.Struct({ "acceptance": Schema.optionalKey(Schema.String.annotate({ "description": "Replaces the acceptance criteria." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(20000).annotate({ "expected": "a string with at most 20000 code points" })).check(Schema.isPattern(new globalThis.RegExp("\\S", "u")).annotate({ "expected": "a string matching the RegExp \\S" }))), "assignee": Schema.optionalKey(Assignee), "clear": Schema.optionalKey(Schema.Array(Schema.Literals(["parent", "assignee", "milestone", "due", "description"])).annotate({ "description": "Fields to empty. A field that the call also gives keeps the given value. Notes cannot be emptied." }).check(Schema.isMaxLength(8).annotate({ "expected": "a value with a length of at most 8" }))), "confidence": Schema.optionalKey(Schema.Literals(["high", "medium", "low"]).annotate({ "description": "`high` only when the words clearly authorize the move without interpretation; otherwise ask the human." })), "description": Schema.optionalKey(Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(20000).annotate({ "expected": "a string with at most 20000 code points" }))), "due": Schema.optionalKey(Date), "humanWords": Schema.optionalKey(Schema.String.annotate({ "description": "What the human said to you in this session about this issue, quoted. Needs `confidence`." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(400).annotate({ "expected": "a string with at most 400 code points" })).check(Schema.isPattern(new globalThis.RegExp("[^\\s\\u200B-\\u200D\\u2060\\uFEFF]", "u")).annotate({ "expected": "a string matching the RegExp [^\\s\\u200B-\\u200D\\u2060\\uFEFF]" }))), "issue": IssueId, "labels": Schema.optionalKey(Schema.Array(Label).annotate({ "description": "Replaces every label." }).check(Schema.isMaxLength(20).annotate({ "expected": "a value with a length of at most 20" }))), "milestone": Schema.optionalKey(Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(64).annotate({ "expected": "a string with at most 64 code points" }))), "notes": Schema.optionalKey(Schema.String.annotate({ "description": "Adds a note, by the caller, after the earlier ones. It never changes or removes a note." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(20000).annotate({ "expected": "a string with at most 20000 code points" }))), "order": Schema.optionalKey(Schema.Finite), "parent": Schema.optionalKey(IssueId), "priority": Schema.optionalKey(Priority), "reason": Schema.optionalKey(Schema.String.annotate({ "description": "Why the change is made, in free text. It goes in the message of the database commit, after the operation." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(500).annotate({ "expected": "a string with at most 500 code points" }))), "revision": Schema.Number.annotate({ "description": "The `revision` of the issue as the caller last read it." }).check(Schema.isInt().annotate({ "expected": "an integer" })).check(Schema.isGreaterThanOrEqualTo(1).annotate({ "expected": "a value greater than or equal to 1" })), "status": Schema.optionalKey(Status), "title": Schema.optionalKey(Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(200).annotate({ "expected": "a string with at most 200 code points" }))) }).annotate({ "title": "IssueUpdateInput" }), checkIssueUpdateInput),
  { "additionalProperties":false,"properties":{"acceptance":{"description":"Replaces the acceptance criteria.","maxLength":20000,"minLength":1,"pattern":"\\S","type":"string"},"assignee":{"$ref":"#/$defs/Assignee"},"clear":{"description":"Fields to empty. A field that the call also gives keeps the given value. Notes cannot be emptied.","items":{"enum":["parent","assignee","milestone","due","description"],"type":"string"},"maxItems":8,"type":"array"},"confidence":{"description":"`high` only when the words clearly authorize the move without interpretation; otherwise ask the human.","enum":["high","medium","low"],"type":"string"},"description":{"maxLength":20000,"minLength":1,"type":"string"},"due":{"$ref":"#/$defs/Date"},"humanWords":{"description":"What the human said to you in this session about this issue, quoted. Needs `confidence`.","maxLength":400,"minLength":1,"pattern":"[^\\s\\u200B-\\u200D\\u2060\\uFEFF]","type":"string"},"issue":{"$ref":"#/$defs/IssueId"},"labels":{"description":"Replaces every label.","items":{"$ref":"#/$defs/Label"},"maxItems":20,"type":"array"},"milestone":{"maxLength":64,"minLength":1,"type":"string"},"notes":{"description":"Adds a note, by the caller, after the earlier ones. It never changes or removes a note.","maxLength":20000,"minLength":1,"type":"string"},"order":{"type":"number"},"parent":{"$ref":"#/$defs/IssueId"},"priority":{"$ref":"#/$defs/Priority"},"reason":{"description":"Why the change is made, in free text. It goes in the message of the database commit, after the operation.","maxLength":500,"minLength":1,"type":"string"},"revision":{"description":"The `revision` of the issue as the caller last read it.","minimum":1,"type":"integer"},"status":{"$ref":"#/$defs/Status"},"title":{"maxLength":200,"minLength":1,"type":"string"}},"required":["issue","revision"],"title":"IssueUpdateInput","type":"object", $defs },
);
export type IssueUpdateInput = typeof IssueUpdateInput.Type;

export const FailureStale = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "revision": Schema.Int.check(Schema.isGreaterThanOrEqualTo(1).annotate({ "expected": "a value greater than or equal to 1" })), "_tag": Schema.Literal("Stale") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"revision":{"minimum":1,"type":"integer"}},"required":["revision"],"type":"object", $defs },
);
export type FailureStale = typeof FailureStale.Type;

export const IssuesFinishInput = app.withJsonSchema(
  checked(Schema.Struct({ "evidence": Schema.String.annotate({ "description": "What was checked, and how: commands, results, links." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(20000).annotate({ "expected": "a string with at most 20000 code points" })), "issue": Schema.Array(IssueId).annotate({ "description": "The issues to finish: give the flag once per issue." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxLength(50).annotate({ "expected": "a value with a length of at most 50" })) }).annotate({ "title": "IssuesFinishInput" }), checkIssuesFinishInput),
  { "additionalProperties":false,"properties":{"evidence":{"description":"What was checked, and how: commands, results, links.","maxLength":20000,"minLength":1,"type":"string"},"issue":{"description":"The issues to finish: give the flag once per issue.","items":{"$ref":"#/$defs/IssueId"},"maxItems":50,"minItems":1,"type":"array"}},"required":["issue","evidence"],"title":"IssuesFinishInput","type":"object", $defs },
);
export type IssuesFinishInput = typeof IssuesFinishInput.Type;

export const IssuesFinishOutput = app.withJsonSchema(
  checked(Schema.StructWithRest(Schema.Struct({ "items": Schema.Array(IssueSummary).annotate({ "description": "The issues as the call left them, in the order given." }).check(Schema.isMaxLength(50).annotate({ "expected": "a value with a length of at most 50" })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "title": "IssuesFinishAnswer" }), checkIssuesFinishOutput),
  { "properties":{"items":{"description":"The issues as the call left them, in the order given.","items":{"$ref":"#/$defs/IssueSummary"},"maxItems":50,"type":"array"}},"required":["items"],"title":"IssuesFinishAnswer","type":"object", $defs },
);
export type IssuesFinishOutput = typeof IssuesFinishOutput.Type;

export const FailureNotFinished = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "failure": Schema.Union([Schema.StructWithRest(Schema.Struct({ "id": Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(64).annotate({ "expected": "a string with at most 64 code points" })), "kind": Schema.Literals(["issue", "project", "view", "session", "notification"]), "_tag": Schema.Literal("NotFound") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]), Schema.StructWithRest(Schema.Struct({ "claim": Claim, "issue": IssueId, "_tag": Schema.Literal("Held") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]), Schema.StructWithRest(Schema.Struct({ "_tag": Schema.Literal("HumanOnly") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]), Schema.StructWithRest(Schema.Struct({ "bases": Schema.Array(IssueId).annotate({ "description": "The issues it is stacked on that are not merged: not in the workflow's `merge` status or a later status, or in a status of the canceled category. A move into a canceled status is never refused." }), "issue": IssueId, "_tag": Schema.Literal("BaseNotMerged") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]), Schema.StructWithRest(Schema.Struct({ "issue": IssueId, "_tag": Schema.Literal("NotClaimed") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]), Schema.StructWithRest(Schema.Struct({ "issue": IssueId, "status": Schema.suspend((): Schema.Codec<Status> => Status).annotate({ "description": "The status of the canceled category that the issue is in." }), "_tag": Schema.Literal("Resolved") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))])], { mode: "oneOf" }).annotate({ "description": "The failure of `issue.finish` on that issue, with its `_tag`." }), "issue": IssueId, "_tag": Schema.Literal("NotFinished") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"failure":{"description":"The failure of `issue.finish` on that issue, with its `_tag`.","oneOf":[{"allOf":[{"$ref":"#/$defs/NotFound"},{"properties":{"_tag":{"const":"NotFound"}},"required":["_tag"]}]},{"allOf":[{"$ref":"#/$defs/Held"},{"properties":{"_tag":{"const":"Held"}},"required":["_tag"]}]},{"allOf":[{"$ref":"#/$defs/HumanOnly"},{"properties":{"_tag":{"const":"HumanOnly"}},"required":["_tag"]}]},{"allOf":[{"$ref":"#/$defs/BaseNotMerged"},{"properties":{"_tag":{"const":"BaseNotMerged"}},"required":["_tag"]}]},{"allOf":[{"$ref":"#/$defs/NotClaimed"},{"properties":{"_tag":{"const":"NotClaimed"}},"required":["_tag"]}]},{"allOf":[{"$ref":"#/$defs/Resolved"},{"properties":{"_tag":{"const":"Resolved"}},"required":["_tag"]}]}]},"issue":{"$ref":"#/$defs/IssueId"}},"required":["issue","failure"],"type":"object", $defs },
);
export type FailureNotFinished = typeof FailureNotFinished.Type;

export const NotificationCreateInput = app.withJsonSchema(
  checked(Schema.Struct({ "enabled": Schema.optionalKey(Schema.Boolean.annotate({ "description": "Whether delivery to this sink is enabled. Default: true.", "default": true })), "events": Schema.optionalKey(Schema.Array(NotificationEvent).annotate({ "description": "Events that trigger this sink. Default: all four high-signal events." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxLength(4).annotate({ "expected": "a value with a length of at most 4" }))), "format": Schema.optionalKey(NotificationFormat), "name": NotificationSinkName, "project": Schema.optionalKey(ProjectKey), "secret": Schema.optionalKey(Schema.String.annotate({ "description": "Optional HMAC-SHA256 signing secret sent as `X-Quadratique-Signature-256` (write-only)." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(512).annotate({ "expected": "a string with at most 512 code points" }))), "url": Schema.String.annotate({ "description": "Public HTTPS destination URL (write-only; never returned after creation)." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(2048).annotate({ "expected": "a string with at most 2048 code points" })) }).annotate({ "title": "NotificationCreateInput" }), checkNotificationCreateInput),
  { "additionalProperties":false,"properties":{"enabled":{"default":true,"description":"Whether delivery to this sink is enabled. Default: true.","type":"boolean"},"events":{"description":"Events that trigger this sink. Default: all four high-signal events.","items":{"$ref":"#/$defs/NotificationEvent"},"maxItems":4,"minItems":1,"type":"array"},"format":{"$ref":"#/$defs/NotificationFormat"},"name":{"$ref":"#/$defs/NotificationSinkName"},"project":{"$ref":"#/$defs/ProjectKey"},"secret":{"description":"Optional HMAC-SHA256 signing secret sent as `X-Quadratique-Signature-256` (write-only).","maxLength":512,"minLength":1,"type":"string"},"url":{"description":"Public HTTPS destination URL (write-only; never returned after creation).","maxLength":2048,"minLength":1,"type":"string"}},"required":["name","url"],"title":"NotificationCreateInput","type":"object", $defs },
);
export type NotificationCreateInput = typeof NotificationCreateInput.Type;

export const FailureAdminOnly = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "_tag": Schema.Literal("AdminOnly") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "$ref":"#/$defs/AdminOnly", $defs },
);
export type FailureAdminOnly = typeof FailureAdminOnly.Type;

export const FailureInvalidWebhookUrl = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "reason": Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(500).annotate({ "expected": "a string with at most 500 code points" })), "_tag": Schema.Literal("InvalidWebhookUrl") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"reason":{"maxLength":500,"minLength":1,"type":"string"}},"required":["reason"],"type":"object", $defs },
);
export type FailureInvalidWebhookUrl = typeof FailureInvalidWebhookUrl.Type;

export const FailureNameTaken = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "name": NotificationSinkName, "_tag": Schema.Literal("NameTaken") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"name":{"$ref":"#/$defs/NotificationSinkName"}},"required":["name"],"type":"object", $defs },
);
export type FailureNameTaken = typeof FailureNameTaken.Type;

export const FailureTooManySinks = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "most": Schema.Literal(20), "_tag": Schema.Literal("TooManySinks") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"most":{"const":20,"type":"integer"}},"required":["most"],"type":"object", $defs },
);
export type FailureTooManySinks = typeof FailureTooManySinks.Type;

export const NotificationDeleteInput = app.withJsonSchema(
  checked(Schema.Struct({ "id": NotificationSinkId }).annotate({ "title": "NotificationDeleteInput" }), checkNotificationDeleteInput),
  { "additionalProperties":false,"properties":{"id":{"$ref":"#/$defs/NotificationSinkId"}},"required":["id"],"title":"NotificationDeleteInput","type":"object", $defs },
);
export type NotificationDeleteInput = typeof NotificationDeleteInput.Type;

export const NotificationDeleteOutput = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "deleted": Schema.Boolean, "id": NotificationSinkId }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "title": "NotificationDeleted" }),
  { "properties":{"deleted":{"type":"boolean"},"id":{"$ref":"#/$defs/NotificationSinkId"}},"required":["id","deleted"],"title":"NotificationDeleted","type":"object", $defs },
);
export type NotificationDeleteOutput = typeof NotificationDeleteOutput.Type;

export const NotificationListOutput = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "items": Schema.Array(NotificationSink).annotate({ "description": "Configured notification sinks, ordered by name." }).check(Schema.isMaxLength(20).annotate({ "expected": "a value with a length of at most 20" })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "title": "NotificationList" }),
  { "properties":{"items":{"description":"Configured notification sinks, ordered by name.","items":{"$ref":"#/$defs/NotificationSink"},"maxItems":20,"type":"array"}},"required":["items"],"title":"NotificationList","type":"object", $defs },
);
export type NotificationListOutput = typeof NotificationListOutput.Type;

export const NotificationTestInput = app.withJsonSchema(
  checked(Schema.Struct({ "id": NotificationSinkId }).annotate({ "title": "NotificationTestInput" }), checkNotificationTestInput),
  { "additionalProperties":false,"properties":{"id":{"$ref":"#/$defs/NotificationSinkId"}},"required":["id"],"title":"NotificationTestInput","type":"object", $defs },
);
export type NotificationTestInput = typeof NotificationTestInput.Type;

export const NotificationTestOutput = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "delivered": Schema.Boolean, "id": NotificationSinkId, "status": Schema.optionalKey(Schema.Number.annotate({ "description": "HTTP response status returned by the destination, when a response was received." }).check(Schema.isInt().annotate({ "expected": "an integer" })).check(Schema.isGreaterThanOrEqualTo(100).annotate({ "expected": "a value greater than or equal to 100" })).check(Schema.isLessThanOrEqualTo(599).annotate({ "expected": "a value less than or equal to 599" }))) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "title": "NotificationTestResult" }),
  { "properties":{"delivered":{"type":"boolean"},"id":{"$ref":"#/$defs/NotificationSinkId"},"status":{"description":"HTTP response status returned by the destination, when a response was received.","maximum":599,"minimum":100,"type":"integer"}},"required":["id","delivered"],"title":"NotificationTestResult","type":"object", $defs },
);
export type NotificationTestOutput = typeof NotificationTestOutput.Type;

export const NotificationUpdateInput = app.withJsonSchema(
  checked(Schema.Struct({ "clearProject": Schema.optionalKey(Schema.Boolean.annotate({ "description": "Remove project scoping so the sink receives events from all projects.", "default": false })), "clearSecret": Schema.optionalKey(Schema.Boolean.annotate({ "description": "Remove the stored signing secret.", "default": false })), "enabled": Schema.optionalKey(Schema.Boolean.annotate({ "description": "Enable or pause delivery to this sink." })), "events": Schema.optionalKey(Schema.Array(NotificationEvent).annotate({ "description": "Replacement set of events that trigger this sink." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxLength(4).annotate({ "expected": "a value with a length of at most 4" }))), "format": Schema.optionalKey(NotificationFormat), "id": NotificationSinkId, "name": Schema.optionalKey(NotificationSinkName), "project": Schema.optionalKey(ProjectKey), "secret": Schema.optionalKey(Schema.String.annotate({ "description": "Replacement HMAC-SHA256 signing secret (write-only)." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(512).annotate({ "expected": "a string with at most 512 code points" }))), "url": Schema.optionalKey(Schema.String.annotate({ "description": "Replacement public HTTPS destination URL (write-only)." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(2048).annotate({ "expected": "a string with at most 2048 code points" }))) }).annotate({ "title": "NotificationUpdateInput" }), checkNotificationUpdateInput),
  { "additionalProperties":false,"properties":{"clearProject":{"default":false,"description":"Remove project scoping so the sink receives events from all projects.","type":"boolean"},"clearSecret":{"default":false,"description":"Remove the stored signing secret.","type":"boolean"},"enabled":{"description":"Enable or pause delivery to this sink.","type":"boolean"},"events":{"description":"Replacement set of events that trigger this sink.","items":{"$ref":"#/$defs/NotificationEvent"},"maxItems":4,"minItems":1,"type":"array"},"format":{"$ref":"#/$defs/NotificationFormat"},"id":{"$ref":"#/$defs/NotificationSinkId"},"name":{"$ref":"#/$defs/NotificationSinkName"},"project":{"$ref":"#/$defs/ProjectKey"},"secret":{"description":"Replacement HMAC-SHA256 signing secret (write-only).","maxLength":512,"minLength":1,"type":"string"},"url":{"description":"Replacement public HTTPS destination URL (write-only).","maxLength":2048,"minLength":1,"type":"string"}},"required":["id"],"title":"NotificationUpdateInput","type":"object", $defs },
);
export type NotificationUpdateInput = typeof NotificationUpdateInput.Type;

export const ProgramUpgradeInput = app.withJsonSchema(
  checked(Schema.Struct({ "allow-downgrade": Schema.optionalKey(Schema.Boolean.annotate({ "description": "Install the latest release also when it is older than this build." })), "check": Schema.optionalKey(Schema.Boolean.annotate({ "description": "Say the installed and the latest version and list the repositories, changing nothing." })), "skills": Schema.optionalKey(Schema.Boolean.annotate({ "description": "Only list the repositories, for this build, without the network. Not with `check` or `allow-downgrade`." })) }).annotate({ "title": "ProgramUpgradeInput" }), checkProgramUpgradeInput),
  { "additionalProperties":false,"properties":{"allow-downgrade":{"description":"Install the latest release also when it is older than this build.","type":"boolean"},"check":{"description":"Say the installed and the latest version and list the repositories, changing nothing.","type":"boolean"},"skills":{"description":"Only list the repositories, for this build, without the network. Not with `check` or `allow-downgrade`.","type":"boolean"}},"title":"ProgramUpgradeInput","type":"object", $defs },
);
export type ProgramUpgradeInput = typeof ProgramUpgradeInput.Type;

export const ProgramUpgradeOutput = app.withJsonSchema(
  Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" })).annotate({ "title": "ProgramUpgrade" }),
  { "title":"ProgramUpgrade","type":"object", $defs },
);
export type ProgramUpgradeOutput = typeof ProgramUpgradeOutput.Type;

export const ProjectCreateInput = app.withJsonSchema(
  checked(Schema.Struct({ "dangerously-take-key": Schema.optionalKey(Schema.Boolean.annotate({ "description": "Human only. Take the key from a project that currently holds or reserves it; refused with `ClaimsHeld` while the losing project holds a claim.", "default": false })), "defaultBranch": Schema.optionalKey(Schema.String.annotate({ "description": "The branch whose commits are merged work. Default: the repository's `origin/HEAD`, else the branch checked out in its main worktree, else `main`." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(255).annotate({ "expected": "a string with at most 255 code points" }))), "extra": Schema.optionalKey(Extra), "key": ProjectKey, "name": Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(100).annotate({ "expected": "a string with at most 100 code points" })), "noRemote": Schema.optionalKey(Schema.Boolean.annotate({ "description": "Bind no git repository and no remote, even when the caller is in one. With `remote` too, the call fails with `invalid-input`.", "default": false })), "remote": Schema.optionalKey(Schema.String.annotate({ "description": "Canonical repository remote URL. When it differs from the working copy's remote, the working copy's repository is not auto-bound." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(512).annotate({ "expected": "a string with at most 512 code points" }))) }).annotate({ "title": "ProjectCreateInput" }), checkProjectCreateInput),
  { "additionalProperties":false,"properties":{"dangerously-take-key":{"default":false,"description":"Human only. Take the key from a project that currently holds or reserves it; refused with `ClaimsHeld` while the losing project holds a claim.","type":"boolean"},"defaultBranch":{"description":"The branch whose commits are merged work. Default: the repository's `origin/HEAD`, else the branch checked out in its main worktree, else `main`.","maxLength":255,"minLength":1,"type":"string"},"extra":{"$ref":"#/$defs/Extra"},"key":{"$ref":"#/$defs/ProjectKey"},"name":{"maxLength":100,"minLength":1,"type":"string"},"noRemote":{"default":false,"description":"Bind no git repository and no remote, even when the caller is in one. With `remote` too, the call fails with `invalid-input`.","type":"boolean"},"remote":{"description":"Canonical repository remote URL. When it differs from the working copy's remote, the working copy's repository is not auto-bound.","maxLength":512,"minLength":1,"type":"string"}},"required":["key","name"],"title":"ProjectCreateInput","type":"object", $defs },
);
export type ProjectCreateInput = typeof ProjectCreateInput.Type;

export const FailureClaimsHeld = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "issues": Schema.Array(IssueId).annotate({ "description": "The issues of the project that hold a claim." }), "_tag": Schema.Literal("ClaimsHeld") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "$ref":"#/$defs/ClaimsHeld", $defs },
);
export type FailureClaimsHeld = typeof FailureClaimsHeld.Type;

export const FailureInvalidRemote = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "remote": Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(512).annotate({ "expected": "a string with at most 512 code points" })), "_tag": Schema.Literal("InvalidRemote") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "$ref":"#/$defs/InvalidRemote", $defs },
);
export type FailureInvalidRemote = typeof FailureInvalidRemote.Type;

export const FailureKeyReserved = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "project": ProjectKey, "_tag": Schema.Literal("KeyReserved") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "$ref":"#/$defs/KeyReserved", $defs },
);
export type FailureKeyReserved = typeof FailureKeyReserved.Type;

export const FailureRepositoryBound = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "project": ProjectKey, "_tag": Schema.Literal("RepositoryBound") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "$ref":"#/$defs/RepositoryBound", $defs },
);
export type FailureRepositoryBound = typeof FailureRepositoryBound.Type;

export const ProjectListOutput = app.withJsonSchema(
  checked(Schema.StructWithRest(Schema.Struct({ "items": Schema.Array(Project) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "title": "ProjectList" }), checkProjectListOutput),
  { "properties":{"items":{"items":{"$ref":"#/$defs/Project"},"type":"array"}},"required":["items"],"title":"ProjectList","type":"object", $defs },
);
export type ProjectListOutput = typeof ProjectListOutput.Type;

export const ProjectRebindInput = app.withJsonSchema(
  checked(Schema.Struct({ "project": ProjectKey, "reason": Schema.optionalKey(Schema.String.annotate({ "description": "Why the change is made, in free text. It goes in the message of the database commit, after the operation." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(500).annotate({ "expected": "a string with at most 500 code points" }))), "remote": Schema.optionalKey(Schema.String.annotate({ "description": "Canonical or raw Git remote URL override (default: detected from the repository)." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(512).annotate({ "expected": "a string with at most 512 code points" }))) }).annotate({ "title": "ProjectRebindInput" }), checkProjectRebindInput),
  { "additionalProperties":false,"properties":{"project":{"$ref":"#/$defs/ProjectKey"},"reason":{"description":"Why the change is made, in free text. It goes in the message of the database commit, after the operation.","maxLength":500,"minLength":1,"type":"string"},"remote":{"description":"Canonical or raw Git remote URL override (default: detected from the repository).","maxLength":512,"minLength":1,"type":"string"}},"required":["project"],"title":"ProjectRebindInput","type":"object", $defs },
);
export type ProjectRebindInput = typeof ProjectRebindInput.Type;

export const ProjectRenameInput = app.withJsonSchema(
  checked(Schema.Struct({ "dangerously-take-key": Schema.optionalKey(Schema.Boolean.annotate({ "description": "Human only. Take the key from another project that currently holds or reserves it; refused with `ClaimsHeld` while the losing project holds a claim.", "default": false })), "key": ProjectKey, "project": ProjectKey, "reason": Schema.optionalKey(Schema.String.annotate({ "description": "Why the change is made, in free text. It goes in the message of the database commit, after the operation." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(500).annotate({ "expected": "a string with at most 500 code points" }))) }).annotate({ "title": "ProjectRenameInput" }), checkProjectRenameInput),
  { "additionalProperties":false,"properties":{"dangerously-take-key":{"default":false,"description":"Human only. Take the key from another project that currently holds or reserves it; refused with `ClaimsHeld` while the losing project holds a claim.","type":"boolean"},"key":{"$ref":"#/$defs/ProjectKey"},"project":{"$ref":"#/$defs/ProjectKey"},"reason":{"description":"Why the change is made, in free text. It goes in the message of the database commit, after the operation.","maxLength":500,"minLength":1,"type":"string"}},"required":["project","key"],"title":"ProjectRenameInput","type":"object", $defs },
);
export type ProjectRenameInput = typeof ProjectRenameInput.Type;

export const ProjectUpdateInput = app.withJsonSchema(
  checked(Schema.Struct({ "bindRepository": Schema.optionalKey(Schema.Boolean.annotate({ "description": "Bind the git repository of the caller's working directory to the project.", "default": false })), "defaultBranch": Schema.optionalKey(Schema.String.annotate({ "description": "The branch whose commits are merged work." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(255).annotate({ "expected": "a string with at most 255 code points" }))), "extra": Schema.optionalKey(Schema.suspend((): Schema.Codec<Extra> => Extra).annotate({ "description": "Replaces every extra field; `{}` empties them." })), "name": Schema.optionalKey(Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(100).annotate({ "expected": "a string with at most 100 code points" }))), "preserveBoundSince": Schema.optionalKey(Schema.Boolean.annotate({ "description": "Preserve projects.bound_since when rebinding a repository or remote so existing claims and landings stay attributed.", "default": false })), "project": ProjectKey, "reason": Schema.optionalKey(Schema.String.annotate({ "description": "Why the change is made, in free text. It goes in the message of the database commit, after the operation." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(500).annotate({ "expected": "a string with at most 500 code points" }))), "remote": Schema.optionalKey(Schema.String.annotate({ "description": "Set or update the canonical repository remote URL." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(512).annotate({ "expected": "a string with at most 512 code points" }))), "workflow": Schema.optionalKey(Workflow) }).annotate({ "title": "ProjectUpdateInput" }), checkProjectUpdateInput),
  { "additionalProperties":false,"properties":{"bindRepository":{"default":false,"description":"Bind the git repository of the caller's working directory to the project.","type":"boolean"},"defaultBranch":{"description":"The branch whose commits are merged work.","maxLength":255,"minLength":1,"type":"string"},"extra":{"$ref":"#/$defs/Extra","description":"Replaces every extra field; `{}` empties them."},"name":{"maxLength":100,"minLength":1,"type":"string"},"preserveBoundSince":{"default":false,"description":"Preserve projects.bound_since when rebinding a repository or remote so existing claims and landings stay attributed.","type":"boolean"},"project":{"$ref":"#/$defs/ProjectKey"},"reason":{"description":"Why the change is made, in free text. It goes in the message of the database commit, after the operation.","maxLength":500,"minLength":1,"type":"string"},"remote":{"description":"Set or update the canonical repository remote URL.","maxLength":512,"minLength":1,"type":"string"},"workflow":{"$ref":"#/$defs/Workflow"}},"required":["project"],"title":"ProjectUpdateInput","type":"object", $defs },
);
export type ProjectUpdateInput = typeof ProjectUpdateInput.Type;

export const FailureDuplicateStatus = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "status": Status, "_tag": Schema.Literal("DuplicateStatus") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"status":{"$ref":"#/$defs/Status"}},"required":["status"],"type":"object", $defs },
);
export type FailureDuplicateStatus = typeof FailureDuplicateStatus.Type;

export const FailureInvalidMove = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "move": Move, "problem": Schema.Literals(["missing", "category", "merge", "order"]).annotate({ "description": "`missing`: `status` is not in `statuses`. `category`: `status` is of another category than the move requires. `merge`: `move` is `claim` or `review`, and `status` is the `merge` status. `order`: `move` is `checks`, and `status` is not after the `merge` status, or the workflow has no `merge` move." }), "status": Status, "_tag": Schema.Literal("InvalidMove") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"move":{"$ref":"#/$defs/Move"},"problem":{"description":"`missing`: `status` is not in `statuses`. `category`: `status` is of another category than the move requires. `merge`: `move` is `claim` or `review`, and `status` is the `merge` status. `order`: `move` is `checks`, and `status` is not after the `merge` status, or the workflow has no `merge` move.","enum":["missing","category","merge","order"],"type":"string"},"status":{"$ref":"#/$defs/Status"}},"required":["move","status","problem"],"type":"object", $defs },
);
export type FailureInvalidMove = typeof FailureInvalidMove.Type;

export const FailureMergedBeforeBase = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "issues": Schema.Array(IssueId).annotate({ "description": "The issues that would be at the `merge` status or later while an issue they are stacked on is not merged." }), "_tag": Schema.Literal("MergedBeforeBase") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "$ref":"#/$defs/MergedBeforeBase", $defs },
);
export type FailureMergedBeforeBase = typeof FailureMergedBeforeBase.Type;

export const FailureStatusInUse = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "issues": Schema.Array(IssueId), "statuses": Schema.Array(Status).annotate({ "description": "The statuses that issues are in and that the new workflow drops or puts in another category." }).check(Schema.isMaxLength(20).annotate({ "expected": "a value with a length of at most 20" })), "_tag": Schema.Literal("StatusInUse") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"issues":{"items":{"$ref":"#/$defs/IssueId"},"type":"array"},"statuses":{"description":"The statuses that issues are in and that the new workflow drops or puts in another category.","items":{"$ref":"#/$defs/Status"},"maxItems":20,"type":"array"}},"required":["statuses","issues"],"type":"object", $defs },
);
export type FailureStatusInUse = typeof FailureStatusInUse.Type;

export const ServerPairOutput = app.withJsonSchema(
  Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" })).annotate({ "title": "ServerPaired" }),
  { "title":"ServerPaired","type":"object", $defs },
);
export type ServerPairOutput = typeof ServerPairOutput.Type;

export const FailureNoUi = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "message": Schema.String.annotate({ "description": "What to do: run server.stop, then server.start with `ui`." }), "_tag": Schema.Literal("NoUi") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"message":{"description":"What to do: run server.stop, then server.start with `ui`.","type":"string"}},"required":["message"],"type":"object", $defs },
);
export type FailureNoUi = typeof FailureNoUi.Type;

export const ServerSignOutOutput = app.withJsonSchema(
  Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" })).annotate({ "title": "ServerSignedOut" }),
  { "title":"ServerSignedOut","type":"object", $defs },
);
export type ServerSignOutOutput = typeof ServerSignOutOutput.Type;

export const ServerStartInput = app.withJsonSchema(
  checked(Schema.Struct({ "foreground": Schema.optionalKey(Schema.Boolean.annotate({ "description": "Run the server in this process until SIGINT or SIGTERM, for systemd or launchd. Refused with `AlreadyRunning` while a server runs. Never pass it as an agent." })), "origin": Schema.optionalKey(Schema.String.annotate({ "description": "The address a browser uses to reach the web app through a reverse proxy, such as http://quadratique.localhost: http or https, a host, and a port when it is not the scheme's own. The web app then also answers there, and its links use it. Any name works; the browser's token protects the data. Only with `ui`." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(300).annotate({ "expected": "a string with at most 300 code points" }))), "ui": Schema.optionalKey(Schema.Number.annotate({ "description": "Serve the web app on this port of 127.0.0.1, which a reverse proxy can target; 0 lets the system choose. Without it, no TCP port." }).check(Schema.isInt().annotate({ "expected": "an integer" })).check(Schema.isGreaterThanOrEqualTo(0).annotate({ "expected": "a value greater than or equal to 0" })).check(Schema.isLessThanOrEqualTo(65535).annotate({ "expected": "a value less than or equal to 65535" }))) }).annotate({ "title": "ServerStartInput" }), checkServerStartInput),
  { "additionalProperties":false,"properties":{"foreground":{"description":"Run the server in this process until SIGINT or SIGTERM, for systemd or launchd. Refused with `AlreadyRunning` while a server runs. Never pass it as an agent.","type":"boolean"},"origin":{"description":"The address a browser uses to reach the web app through a reverse proxy, such as http://quadratique.localhost: http or https, a host, and a port when it is not the scheme's own. The web app then also answers there, and its links use it. Any name works; the browser's token protects the data. Only with `ui`.","maxLength":300,"minLength":1,"type":"string"},"ui":{"description":"Serve the web app on this port of 127.0.0.1, which a reverse proxy can target; 0 lets the system choose. Without it, no TCP port.","maximum":65535,"minimum":0,"type":"integer"}},"title":"ServerStartInput","type":"object", $defs },
);
export type ServerStartInput = typeof ServerStartInput.Type;

export const ServerStartOutput = app.withJsonSchema(
  Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" })).annotate({ "title": "ServerStarted" }),
  { "title":"ServerStarted","type":"object", $defs },
);
export type ServerStartOutput = typeof ServerStartOutput.Type;

export const FailureAlreadyRunning = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "message": Schema.String.annotate({ "description": "What to do: run server.stop, then start again." }), "pid": Schema.Int, "_tag": Schema.Literal("AlreadyRunning") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"message":{"description":"What to do: run server.stop, then start again.","type":"string"},"pid":{"type":"integer"}},"required":["pid","message"],"type":"object", $defs },
);
export type FailureAlreadyRunning = typeof FailureAlreadyRunning.Type;

export const FailurePortInUse = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "message": Schema.String.annotate({ "description": "What to do: give another port, or stop the program that holds it." }), "port": Schema.Int, "_tag": Schema.Literal("PortInUse") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"message":{"description":"What to do: give another port, or stop the program that holds it.","type":"string"},"port":{"type":"integer"}},"required":["port","message"],"type":"object", $defs },
);
export type FailurePortInUse = typeof FailurePortInUse.Type;

export const FailureRunsWithOtherSettings = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "message": Schema.String.annotate({ "description": "What to do: run server.stop, then start again." }), "origin": Schema.optionalKey(Schema.String.annotate({ "description": "The proxy origin of the server that runs, when it has one." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(300).annotate({ "expected": "a string with at most 300 code points" }))), "pid": Schema.Int, "ui": Schema.optionalKey(Schema.Number.annotate({ "description": "The port of the web app of the server that runs, when it has one." }).check(Schema.isInt().annotate({ "expected": "an integer" }))), "_tag": Schema.Literal("RunsWithOtherSettings") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"message":{"description":"What to do: run server.stop, then start again.","type":"string"},"origin":{"description":"The proxy origin of the server that runs, when it has one.","maxLength":300,"minLength":1,"type":"string"},"pid":{"type":"integer"},"ui":{"description":"The port of the web app of the server that runs, when it has one.","type":"integer"}},"required":["pid","message"],"type":"object", $defs },
);
export type FailureRunsWithOtherSettings = typeof FailureRunsWithOtherSettings.Type;

export const ServerStatusOutput = app.withJsonSchema(
  Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" })).annotate({ "title": "ServerStatus" }),
  { "title":"ServerStatus","type":"object", $defs },
);
export type ServerStatusOutput = typeof ServerStatusOutput.Type;

export const ServerStopOutput = app.withJsonSchema(
  Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" })).annotate({ "title": "ServerStopped" }),
  { "title":"ServerStopped","type":"object", $defs },
);
export type ServerStopOutput = typeof ServerStopOutput.Type;

export const SessionListOutput = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "items": Schema.Array(AuthSession).annotate({ "description": "Active browser sessions for the authenticated user, newest first." }) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "title": "SessionList" }),
  { "properties":{"items":{"description":"Active browser sessions for the authenticated user, newest first.","items":{"$ref":"#/$defs/AuthSession"},"type":"array"}},"required":["items"],"title":"SessionList","type":"object", $defs },
);
export type SessionListOutput = typeof SessionListOutput.Type;

export const SessionRevokeInput = app.withJsonSchema(
  checked(Schema.Struct({ "session": SessionId }).annotate({ "title": "SessionRevokeInput" }), checkSessionRevokeInput),
  { "additionalProperties":false,"properties":{"session":{"$ref":"#/$defs/SessionId"}},"required":["session"],"title":"SessionRevokeInput","type":"object", $defs },
);
export type SessionRevokeInput = typeof SessionRevokeInput.Type;

export const SessionRevokeOutput = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "revoked": Schema.Boolean, "session": SessionId }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "title": "SessionRevoked" }),
  { "properties":{"revoked":{"type":"boolean"},"session":{"$ref":"#/$defs/SessionId"}},"required":["session","revoked"],"title":"SessionRevoked","type":"object", $defs },
);
export type SessionRevokeOutput = typeof SessionRevokeOutput.Type;

export const TokenCreateInput = app.withJsonSchema(
  checked(Schema.Struct({ "file": Schema.String.annotate({ "description": "The absolute path of a file that does not exist yet, outside the server's data folder. The value is written there and nowhere else." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(4096).annotate({ "expected": "a string with at most 4096 code points" })), "label": Schema.String.annotate({ "description": "The name of the agent that the token stands for: lowercase letters, digits and single hyphens, as a role. Unique among the tokens, and never the name of one of the server's own actors (`quadratique`, `agent`, `browser`, `human`), else `LabelTaken`." }).check(Schema.isMaxCodePoints(32).annotate({ "expected": "a string with at most 32 code points" })).check(Schema.isPattern(new globalThis.RegExp("^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "u")).annotate({ "expected": "a string matching the RegExp ^[a-z][a-z0-9]*(-[a-z0-9]+)*$" })) }).annotate({ "title": "TokenCreateInput" }), checkTokenCreateInput),
  { "additionalProperties":false,"properties":{"file":{"description":"The absolute path of a file that does not exist yet, outside the server's data folder. The value is written there and nowhere else.","maxLength":4096,"minLength":1,"type":"string"},"label":{"description":"The name of the agent that the token stands for: lowercase letters, digits and single hyphens, as a role. Unique among the tokens, and never the name of one of the server's own actors (`quadratique`, `agent`, `browser`, `human`), else `LabelTaken`.","maxLength":32,"pattern":"^[a-z][a-z0-9]*(-[a-z0-9]+)*$","type":"string"}},"required":["label","file"],"title":"TokenCreateInput","type":"object", $defs },
);
export type TokenCreateInput = typeof TokenCreateInput.Type;

export const TokenCreateOutput = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "file": Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(4096).annotate({ "expected": "a string with at most 4096 code points" })), "label": Schema.String.annotate({ "description": "The name of the agent that the token stands for: lowercase letters, digits and single hyphens, as a role. Unique among the tokens, and never the name of one of the server's own actors (`quadratique`, `agent`, `browser`, `human`), else `LabelTaken`." }).check(Schema.isMaxCodePoints(32).annotate({ "expected": "a string with at most 32 code points" })).check(Schema.isPattern(new globalThis.RegExp("^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "u")).annotate({ "expected": "a string matching the RegExp ^[a-z][a-z0-9]*(-[a-z0-9]+)*$" })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "title": "TokenCreated" }),
  { "properties":{"file":{"maxLength":4096,"minLength":1,"type":"string"},"label":{"description":"The name of the agent that the token stands for: lowercase letters, digits and single hyphens, as a role. Unique among the tokens, and never the name of one of the server's own actors (`quadratique`, `agent`, `browser`, `human`), else `LabelTaken`.","maxLength":32,"pattern":"^[a-z][a-z0-9]*(-[a-z0-9]+)*$","type":"string"}},"required":["label","file"],"title":"TokenCreated","type":"object", $defs },
);
export type TokenCreateOutput = typeof TokenCreateOutput.Type;

export const FailureFileExists = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "file": Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(4096).annotate({ "expected": "a string with at most 4096 code points" })), "_tag": Schema.Literal("FileExists") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"file":{"maxLength":4096,"minLength":1,"type":"string"}},"required":["file"],"type":"object", $defs },
);
export type FailureFileExists = typeof FailureFileExists.Type;

export const FailureInDataFolder = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "file": Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(4096).annotate({ "expected": "a string with at most 4096 code points" })), "_tag": Schema.Literal("InDataFolder") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"file":{"maxLength":4096,"minLength":1,"type":"string"}},"required":["file"],"type":"object", $defs },
);
export type FailureInDataFolder = typeof FailureInDataFolder.Type;

export const FailureLabelTaken = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "label": Schema.String.annotate({ "description": "The name of the agent that the token stands for: lowercase letters, digits and single hyphens, as a role. Unique among the tokens, and never the name of one of the server's own actors (`quadratique`, `agent`, `browser`, `human`), else `LabelTaken`." }).check(Schema.isMaxCodePoints(32).annotate({ "expected": "a string with at most 32 code points" })).check(Schema.isPattern(new globalThis.RegExp("^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "u")).annotate({ "expected": "a string matching the RegExp ^[a-z][a-z0-9]*(-[a-z0-9]+)*$" })), "_tag": Schema.Literal("LabelTaken") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"label":{"description":"The name of the agent that the token stands for: lowercase letters, digits and single hyphens, as a role. Unique among the tokens, and never the name of one of the server's own actors (`quadratique`, `agent`, `browser`, `human`), else `LabelTaken`.","maxLength":32,"pattern":"^[a-z][a-z0-9]*(-[a-z0-9]+)*$","type":"string"}},"required":["label"],"type":"object", $defs },
);
export type FailureLabelTaken = typeof FailureLabelTaken.Type;

export const FailureNotAbsolute = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "file": Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(4096).annotate({ "expected": "a string with at most 4096 code points" })), "_tag": Schema.Literal("NotAbsolute") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"file":{"maxLength":4096,"minLength":1,"type":"string"}},"required":["file"],"type":"object", $defs },
);
export type FailureNotAbsolute = typeof FailureNotAbsolute.Type;

export const TokenListOutput = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "items": Schema.Array(Schema.StructWithRest(Schema.Struct({ "created": Time, "label": Schema.String.annotate({ "description": "The name of the agent that the token stands for: lowercase letters, digits and single hyphens, as a role. Unique among the tokens, and never the name of one of the server's own actors (`quadratique`, `agent`, `browser`, `human`), else `LabelTaken`." }).check(Schema.isMaxCodePoints(32).annotate({ "expected": "a string with at most 32 code points" })).check(Schema.isPattern(new globalThis.RegExp("^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "u")).annotate({ "expected": "a string matching the RegExp ^[a-z][a-z0-9]*(-[a-z0-9]+)*$" })) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "title": "Token" })).annotate({ "description": "The tokens, oldest first." }) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "title": "TokenList" }),
  { "properties":{"items":{"description":"The tokens, oldest first.","items":{"properties":{"created":{"$ref":"#/$defs/Time"},"label":{"description":"The name of the agent that the token stands for: lowercase letters, digits and single hyphens, as a role. Unique among the tokens, and never the name of one of the server's own actors (`quadratique`, `agent`, `browser`, `human`), else `LabelTaken`.","maxLength":32,"pattern":"^[a-z][a-z0-9]*(-[a-z0-9]+)*$","type":"string"}},"required":["label","created"],"title":"Token","type":"object"},"type":"array"}},"required":["items"],"title":"TokenList","type":"object", $defs },
);
export type TokenListOutput = typeof TokenListOutput.Type;

export const TokenRevokeInput = app.withJsonSchema(
  checked(Schema.Struct({ "label": Schema.String.annotate({ "description": "The name of the agent that the token stands for: lowercase letters, digits and single hyphens, as a role. Unique among the tokens, and never the name of one of the server's own actors (`quadratique`, `agent`, `browser`, `human`), else `LabelTaken`." }).check(Schema.isMaxCodePoints(32).annotate({ "expected": "a string with at most 32 code points" })).check(Schema.isPattern(new globalThis.RegExp("^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "u")).annotate({ "expected": "a string matching the RegExp ^[a-z][a-z0-9]*(-[a-z0-9]+)*$" })) }).annotate({ "title": "TokenRevokeInput" }), checkTokenRevokeInput),
  { "additionalProperties":false,"properties":{"label":{"description":"The name of the agent that the token stands for: lowercase letters, digits and single hyphens, as a role. Unique among the tokens, and never the name of one of the server's own actors (`quadratique`, `agent`, `browser`, `human`), else `LabelTaken`.","maxLength":32,"pattern":"^[a-z][a-z0-9]*(-[a-z0-9]+)*$","type":"string"}},"required":["label"],"title":"TokenRevokeInput","type":"object", $defs },
);
export type TokenRevokeInput = typeof TokenRevokeInput.Type;

export const TokenRevokeOutput = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "label": Schema.String.annotate({ "description": "The name of the agent that the token stands for: lowercase letters, digits and single hyphens, as a role. Unique among the tokens, and never the name of one of the server's own actors (`quadratique`, `agent`, `browser`, `human`), else `LabelTaken`." }).check(Schema.isMaxCodePoints(32).annotate({ "expected": "a string with at most 32 code points" })).check(Schema.isPattern(new globalThis.RegExp("^[a-z][a-z0-9]*(-[a-z0-9]+)*$", "u")).annotate({ "expected": "a string matching the RegExp ^[a-z][a-z0-9]*(-[a-z0-9]+)*$" })), "revoked": Schema.Boolean }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "title": "TokenRevoked" }),
  { "properties":{"label":{"description":"The name of the agent that the token stands for: lowercase letters, digits and single hyphens, as a role. Unique among the tokens, and never the name of one of the server's own actors (`quadratique`, `agent`, `browser`, `human`), else `LabelTaken`.","maxLength":32,"pattern":"^[a-z][a-z0-9]*(-[a-z0-9]+)*$","type":"string"},"revoked":{"type":"boolean"}},"required":["label","revoked"],"title":"TokenRevoked","type":"object", $defs },
);
export type TokenRevokeOutput = typeof TokenRevokeOutput.Type;

export const ViewDeleteInput = app.withJsonSchema(
  checked(Schema.Struct({ "view": SavedViewId }).annotate({ "title": "ViewDeleteInput" }), checkViewDeleteInput),
  { "additionalProperties":false,"properties":{"view":{"$ref":"#/$defs/SavedViewId"}},"required":["view"],"title":"ViewDeleteInput","type":"object", $defs },
);
export type ViewDeleteInput = typeof ViewDeleteInput.Type;

export const ViewRenameInput = app.withJsonSchema(
  checked(Schema.Struct({ "name": SavedViewName, "view": SavedViewId }).annotate({ "title": "ViewRenameInput" }), checkViewRenameInput),
  { "additionalProperties":false,"properties":{"name":{"$ref":"#/$defs/SavedViewName"},"view":{"$ref":"#/$defs/SavedViewId"}},"required":["view","name"],"title":"ViewRenameInput","type":"object", $defs },
);
export type ViewRenameInput = typeof ViewRenameInput.Type;

export const FailureNameTaken2 = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "view": SavedViewId, "_tag": Schema.Literal("NameTaken") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "$ref":"#/$defs/NameTaken", $defs },
);
export type FailureNameTaken2 = typeof FailureNameTaken2.Type;

export const ViewSaveInput = app.withJsonSchema(
  checked(Schema.Struct({ "filter": SavedViewFilter, "name": SavedViewName, "project": Schema.optionalKey(ProjectKey), "replace": Schema.optionalKey(Schema.suspend((): Schema.Codec<SavedViewId> => SavedViewId).annotate({ "description": "The view whose filters the page replaces: the view it showed under `name`." })) }).annotate({ "title": "ViewSaveInput" }), checkViewSaveInput),
  { "additionalProperties":false,"properties":{"filter":{"$ref":"#/$defs/SavedViewFilter"},"name":{"$ref":"#/$defs/SavedViewName"},"project":{"$ref":"#/$defs/ProjectKey"},"replace":{"$ref":"#/$defs/SavedViewId","description":"The view whose filters the page replaces: the view it showed under `name`."}},"required":["name","filter"],"title":"ViewSaveInput","type":"object", $defs },
);
export type ViewSaveInput = typeof ViewSaveInput.Type;

export const FailureRenamed = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "name": SavedViewName, "view": SavedViewId, "_tag": Schema.Literal("Renamed") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "properties":{"name":{"$ref":"#/$defs/SavedViewName"},"view":{"$ref":"#/$defs/SavedViewId"}},"required":["view","name"],"type":"object", $defs },
);
export type FailureRenamed = typeof FailureRenamed.Type;

export const FailureTooManyViews = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "most": Schema.Literal(100), "_tag": Schema.Literal("TooManyViews") }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]),
  { "$ref":"#/$defs/TooManyViews", $defs },
);
export type FailureTooManyViews = typeof FailureTooManyViews.Type;

export const WorkspaceExportInput = app.withJsonSchema(
  checked(Schema.Struct({ "output": Schema.optionalKey(Schema.String.annotate({ "description": "Destination file path, or `-` with `--output -` (omitted writes to standard output)." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(4096).annotate({ "expected": "a string with at most 4096 code points" }))) }).annotate({ "title": "WorkspaceExportInput" }), checkWorkspaceExportInput),
  { "additionalProperties":false,"properties":{"output":{"description":"Destination file path, or `-` with `--output -` (omitted writes to standard output).","maxLength":4096,"minLength":1,"type":"string"}},"title":"WorkspaceExportInput","type":"object", $defs },
);
export type WorkspaceExportInput = typeof WorkspaceExportInput.Type;

export const WorkspaceImportInput = app.withJsonSchema(
  checked(Schema.Struct({ "force": Schema.optionalKey(Schema.Boolean.annotate({ "description": "Replace an existing SQLite store atomically." })), "input": Schema.optionalKey(Schema.String.annotate({ "description": "Source JSONL bundle path, or `-` with `--input -` (omitted reads from standard input)." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(4096).annotate({ "expected": "a string with at most 4096 code points" }))) }).annotate({ "title": "WorkspaceImportInput" }), checkWorkspaceImportInput),
  { "additionalProperties":false,"properties":{"force":{"description":"Replace an existing SQLite store atomically.","type":"boolean"},"input":{"description":"Source JSONL bundle path, or `-` with `--input -` (omitted reads from standard input).","maxLength":4096,"minLength":1,"type":"string"}},"title":"WorkspaceImportInput","type":"object", $defs },
);
export type WorkspaceImportInput = typeof WorkspaceImportInput.Type;

export const WorkspaceImportOutput = app.withJsonSchema(
  Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" })).annotate({ "title": "StoreImport" }),
  { "title":"StoreImport","type":"object", $defs },
);
export type WorkspaceImportOutput = typeof WorkspaceImportOutput.Type;

export const WorkspaceInitInput = app.withJsonSchema(
  checked(Schema.Struct({ "dangerously-take-key": Schema.optionalKey(Schema.Boolean.annotate({ "description": "Human only. Take the key from a project that currently holds or reserves it.", "default": false })), "default-branch": Schema.optionalKey(Schema.String.annotate({ "description": "The branch whose commits are merged work." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(255).annotate({ "expected": "a string with at most 255 code points" }))), "dry-run": Schema.optionalKey(Schema.Boolean.annotate({ "description": "Write nothing, and answer what init would do." })), "key": Schema.optionalKey(Schema.String.annotate({ "description": "The project's key. Default: from the folder's name. init checks it as `project.create` does, before it changes anything." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(100).annotate({ "expected": "a string with at most 100 code points" }))), "name": Schema.optionalKey(Schema.String.annotate({ "description": "The project's name. Default: its key." }).check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(100).annotate({ "expected": "a string with at most 100 code points" }))) }).annotate({ "title": "WorkspaceInitInput" }), checkWorkspaceInitInput),
  { "additionalProperties":false,"properties":{"dangerously-take-key":{"default":false,"description":"Human only. Take the key from a project that currently holds or reserves it.","type":"boolean"},"default-branch":{"description":"The branch whose commits are merged work.","maxLength":255,"minLength":1,"type":"string"},"dry-run":{"description":"Write nothing, and answer what init would do.","type":"boolean"},"key":{"description":"The project's key. Default: from the folder's name. init checks it as `project.create` does, before it changes anything.","maxLength":100,"minLength":1,"type":"string"},"name":{"description":"The project's name. Default: its key.","maxLength":100,"minLength":1,"type":"string"}},"title":"WorkspaceInitInput","type":"object", $defs },
);
export type WorkspaceInitInput = typeof WorkspaceInitInput.Type;

export const WorkspaceInitOutput = app.withJsonSchema(
  Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" })).annotate({ "title": "WorkspaceInit" }),
  { "title":"WorkspaceInit","type":"object", $defs },
);
export type WorkspaceInitOutput = typeof WorkspaceInitOutput.Type;

export const WorkspaceInitTextInput = app.withJsonSchema(
  checked(Schema.Struct({ "file": Schema.Literals(["SKILL.md", "AGENTS.md"]).annotate({ "description": "The setup file." }) }).annotate({ "title": "WorkspaceInitTextInput" }), checkWorkspaceInitTextInput),
  { "additionalProperties":false,"properties":{"file":{"description":"The setup file.","enum":["SKILL.md","AGENTS.md"]}},"required":["file"],"title":"WorkspaceInitTextInput","type":"object", $defs },
);
export type WorkspaceInitTextInput = typeof WorkspaceInitTextInput.Type;

export const WorkspaceInitTextOutput = app.withJsonSchema(
  Schema.String.annotate({ "contentMediaType": "text/markdown" }),
  { "contentMediaType":"text/markdown","type":"string", $defs },
);
export type WorkspaceInitTextOutput = typeof WorkspaceInitTextOutput.Type;

export const WorkspaceInstructionsOutput = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "actor": Actor, "branch": Schema.optionalKey(Schema.String), "project": Schema.optionalKey(ProjectKey), "text": Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(4000).annotate({ "expected": "a string with at most 4000 code points" })), "worktree": Schema.optionalKey(Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(4096).annotate({ "expected": "a string with at most 4096 code points" }))) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "title": "Instructions" }),
  { "properties":{"actor":{"$ref":"#/$defs/Actor"},"branch":{"type":"string"},"project":{"$ref":"#/$defs/ProjectKey"},"text":{"maxLength":4000,"minLength":1,"type":"string"},"worktree":{"maxLength":4096,"minLength":1,"type":"string"}},"required":["text","actor"],"title":"Instructions","type":"object", $defs },
);
export type WorkspaceInstructionsOutput = typeof WorkspaceInstructionsOutput.Type;

export const WorkspaceVerifyOutput = app.withJsonSchema(
  Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" })).annotate({ "title": "StoreVerify" }),
  { "title":"StoreVerify","type":"object", $defs },
);
export type WorkspaceVerifyOutput = typeof WorkspaceVerifyOutput.Type;

export const IssueChangedInput = app.withJsonSchema(
  checked(Schema.Struct({ "issue": Schema.optionalKey(Schema.suspend((): Schema.Codec<IssueId> => IssueId).annotate({ "description": "Only changes to this issue. A commit that changes only a project is not sent." })), "project": Schema.optionalKey(Schema.suspend((): Schema.Codec<ProjectKey> => ProjectKey).annotate({ "description": "Only changes to this project: its issues, and its own members. Default: every project." })) }).annotate({ "title": "IssueChangedInput" }), checkIssueChangedInput),
  { "additionalProperties":false,"properties":{"issue":{"$ref":"#/$defs/IssueId","description":"Only changes to this issue. A commit that changes only a project is not sent."},"project":{"$ref":"#/$defs/ProjectKey","description":"Only changes to this project: its issues, and its own members. Default: every project."}},"title":"IssueChangedInput","type":"object", $defs },
);
export type IssueChangedInput = typeof IssueChangedInput.Type;

export const IssueChangedPayload = app.withJsonSchema(
  checked(Schema.StructWithRest(Schema.Struct({ "at": Schema.String.annotate({ "format": "date-time" }), "author": Actor, "commit": CommitHash, "cut": Schema.optionalKey(Schema.Literal(true).annotate({ "description": "Present when the commit changed more issues than `issues` lists." })), "issues": Schema.Array(ChangedIssue).check(Schema.isMaxLength(500).annotate({ "expected": "a value with a length of at most 500" })), "operation": Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(128).annotate({ "expected": "a string with at most 128 code points" })), "projects": Schema.Array(ProjectKey).annotate({ "description": "The projects whose name, default branch, repository, workflow or extra fields the commit changed, or that it created." }), "reason": Schema.optionalKey(Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(500).annotate({ "expected": "a string with at most 500 code points" }))) }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "title": "IssueChangedPayload" }), checkIssueChangedPayload),
  { "properties":{"at":{"format":"date-time","type":"string"},"author":{"$ref":"#/$defs/Actor"},"commit":{"$ref":"#/$defs/CommitHash"},"cut":{"const":true,"description":"Present when the commit changed more issues than `issues` lists.","type":"boolean"},"issues":{"items":{"$ref":"#/$defs/ChangedIssue"},"maxItems":500,"type":"array"},"operation":{"maxLength":128,"minLength":1,"type":"string"},"projects":{"description":"The projects whose name, default branch, repository, workflow or extra fields the commit changed, or that it created.","items":{"$ref":"#/$defs/ProjectKey"},"type":"array"},"reason":{"maxLength":500,"minLength":1,"type":"string"}},"required":["commit","at","author","operation","issues","projects"],"title":"IssueChangedPayload","type":"object", $defs },
);
export type IssueChangedPayload = typeof IssueChangedPayload.Type;

export const ViewChangedInput = app.withJsonSchema(
  checked(Schema.Record(Schema.String, Schema.Never).annotate({ "title": "ViewChangedInput" }), checkViewChangedInput),
  { "additionalProperties":false,"properties":{},"title":"ViewChangedInput","type":"object", $defs },
);
export type ViewChangedInput = typeof ViewChangedInput.Type;

export const ViewChangedPayload = app.withJsonSchema(
  Schema.StructWithRest(Schema.Struct({ "at": Schema.String.annotate({ "format": "date-time" }), "author": Actor, "commit": CommitHash, "items": Schema.Array(SavedView).check(Schema.isMaxLength(100).annotate({ "expected": "a value with a length of at most 100" })), "operation": Schema.String.check(Schema.isMinLength(1).annotate({ "expected": "a value with a length of at least 1" })).check(Schema.isMaxCodePoints(128).annotate({ "expected": "a string with at most 128 code points" })), "revision": SavedViewRevision }), [Schema.Record(Schema.String, Schema.Json.annotate({ "expected": "JSON value" }))]).annotate({ "title": "ViewChangedPayload" }),
  { "properties":{"at":{"format":"date-time","type":"string"},"author":{"$ref":"#/$defs/Actor"},"commit":{"$ref":"#/$defs/CommitHash"},"items":{"items":{"$ref":"#/$defs/SavedView"},"maxItems":100,"type":"array"},"operation":{"maxLength":128,"minLength":1,"type":"string"},"revision":{"$ref":"#/$defs/SavedViewRevision"}},"required":["commit","at","author","operation","revision","items"],"title":"ViewChangedPayload","type":"object", $defs },
);
export type ViewChangedPayload = typeof ViewChangedPayload.Type;

export const authLogin = {
  id: "auth.login",
  "description": "Authenticate this machine with a hosted Quadratique workspace using OAuth device-code flow (or `--token-file`), save the credential and cached canonical remotes under `$XDG_CONFIG_HOME/quadratique/` (`0700`/`0600`), and record a stable machine ID. Never writes into a repository.",
  "audience": ["cli"],
  input: AuthLoginInput,
  output: AuthLoginOutput,
} as const;

export const historyQuery = {
  id: "history.query",
  "description": "List the changes to one issue, to one project, or to the whole board, newest first, from `asOf` back: who made each, with which operation and reason, from which branch and worktree, and the exact field changes. A commit that changed several issues gives one change for each. Changes nothing.",
  "readOnly": true,
  "audience": ["cli","mcp","socket","web"],
  input: HistoryQueryInput,
  output: HistoryQueryOutput,
  failures: [FailureBadCursor, FailureNotFound, FailureUnknownCommit],
} as const;

export const issueAdvance = {
  id: "issue.advance",
  "description": "For a deploy script on the machine that runs the server: move every issue that landed up to `commit` and waits after the merge to `status`. `status` comes after the workflow's `merge` status and is not of the canceled category, else `NotAfterMerge`. The call first runs one look at the project's git repository and waits for its outcome: `ScanFailed` when the look fails or its git times out, and nothing moves. `commit` must be the hash of a commit in the repository, not of a tag that points to one (`NotInRepository`; a project with no repository has none), and the default branch or its upstream, as the look read them, must reach it (`NotOnDefaultBranch`). An issue landed up to `commit` when the ref watcher recorded at least one landing of it in the project, and every one of them is `commit` or an ancestor of it. Each such issue that is unresolved and in the `merge` status, or after it and before `status`, moves to `status` when the rules of `issue.update` let the caller move it. An unresolved issue before `status` that has a landing and did not move is left: it is before the `merge` status, the caller may not move it, an issue it is stacked on is not merged, or it has a landing that `commit` lacks. Issues at or after `status`, and resolved issues, are in neither list. After a rewrite of the default branch, an issue whose old landing is no longer in the history is never moved: move it by hand. A landing the watcher never saw, such as one before its first look at the project or a branch deleted before its next look, is missed: move that issue by hand. `RepositoryChanged` when the project was bound to another repository or default branch during the call, and nothing moves. Reads the repository, never writes to it, and never fetches: fetch first. The same call again moves nothing. One database commit per capability call that changes something; its author is the caller. A cancelled call can still be committed: read the issue to know.",
  "audience": ["cli","socket"],
  input: IssueAdvanceInput,
  output: IssueAdvanceOutput,
  failures: [FailureNoProject, FailureNotAfterMerge, FailureNotFound, FailureNotInRepository, FailureNotOnDefaultBranch, FailureRepositoryChanged, FailureScanFailed, FailureUnknownStatus],
} as const;

export const issueClaim = {
  id: "issue.claim",
  "description": "Take a ready issue, atomically: no two callers can hold it. The only way to start a claim. Records the caller, its branch and its worktree, and moves the issue to the workflow's `claim` status. The holder is as `Claim` defines it, from any worktree of its session; its repeated call changes nothing and keeps the claim's branch and worktree. Fails with `Held`, naming the holder, when someone else holds it; with `NotReady`, giving the reasons and the unresolved blockers, when it is not ready; and with `NoWorkingCopy` when the caller is not in a git worktree on a branch, or not in `worktree` of the project. Like every move, it fails with `BaseNotMerged` when it would put the issue at the `merge` status or later while an issue it is stacked on is not merged. One database commit per capability call that changes something; its author is the caller. A cancelled call can still be committed: read the issue to know.",
  "audience": ["cli","mcp","socket"],
  input: IssueClaimInput,
  output: IssueAnswer,
  failures: [FailureBaseNotMerged, FailureHeld, FailureNoWorkingCopy, FailureNotFound, FailureNotReady],
} as const;

export const issueCreate = {
  id: "issue.create",
  "description": "Create an issue; the server gives its id. With `key`, a repeated call gives the issue of the first call and creates nothing; the same key with a different input fails with `KeyConflict`. One database commit per capability call that changes something; its author is the caller. A cancelled call can still be committed: read the issue to know.",
  "audience": ["cli","mcp","socket","web","webmcp"],
  input: IssueCreateInput,
  output: IssueCreateOutput,
  failures: [FailureBaseNotMerged, FailureCycle, FailureKeyConflict, FailureNoProject, FailureNotFound, FailureUnknownStatus],
} as const;

export const issueFinish = {
  id: "issue.finish",
  "description": "Finish the work on an issue, with evidence of what was checked. The first case that applies decides. An issue of the canceled category: `Resolved`. Of the completed category, or in the workflow's `merge` status: success, and nothing changes, so a repeat is safe. An agent, on an issue assigned to the human: `HumanOnly`. `humanWords` and `confidence` work as in `issue.update`. An agent that does not hold the issue: `Held` when someone else holds it, `NotClaimed` when nobody does. The holder (as for `issue.claim`, from any worktree of its session), when the claim's branch is not the default branch: the issue moves to the `review` status, keeps its claim and takes the evidence; in the `review` status only the evidence changes. Otherwise (the holder on the default branch, or the human): the claim ends, and the issue moves to the workflow's `merge` status and takes the evidence; in a workflow with no `merge` move, to its first completed status, or, with none of those either, to the `review` status, and the claim stays. In either case, when the status the move ends in is the workflow's `merge` status or a later status that is not canceled, it fails with `BaseNotMerged` while an issue it is stacked on is not merged. One database commit per capability call that changes something; its author is the caller. A cancelled call can still be committed: read the issue to know.",
  "audience": ["cli","mcp","socket","web"],
  input: IssueFinishInput,
  output: IssueAnswer,
  failures: [FailureBaseNotMerged, FailureHeld, FailureHumanOnly, FailureNotClaimed, FailureNotFound, FailureResolved],
} as const;

export const issueGet = {
  id: "issue.get",
  "description": "Give one issue with its body, relations and children; `history.query` with `issue` gives its changes. With `asOf`, as it was then. Changes nothing.",
  "readOnly": true,
  "audience": ["cli","mcp","socket","web","webmcp"],
  input: IssueGetInput,
  output: IssueAnswer,
  failures: [FailureNotFound, FailureUnknownCommit],
} as const;

export const issueImport = {
  id: "issue.import",
  "description": "Import the issues of one source, such as a linter, a scanner or an error tracker, into one project: each becomes an issue with the source `source` and its `key`, and (project, source, key) names at most one issue. By key: no issue yet, create one in the workflow's first unstarted status; an open issue, change the title, description, links, labels, assignee and priority that the import gives where they differ, and nothing else; an issue of the completed category, it came back: it returns to the first unstarted status, and loses the evidence that an import wrote when it finished it (evidence that anyone wrote since stays); an issue of the canceled category: leave it, a person overruled it. When `complete`, each open issue of the source and project whose key the import lacks moves to the workflow's first status of the completed category, with evidence that names the import, and its claim ends (`NoCompletedStatus` when the workflow has none), unless that status is the workflow's `merge` status or after it and an issue it is stacked on is not merged: such an issue stays as it is and is in `left`, and an issue that the import finishes releases the held landings stacked on it; an import that is not complete finishes nothing. An issue that gives `relations` and is not canceled gets exactly those of the relations that imports made from it: the import adds the new ones and removes the others, and never touches a relation made by hand. Each names another key of the source, in this import or imported before (`UnknownKey` otherwise, `SelfLink` for its own key); a new `blocks` fails with `Cycle` when issues would wait on each other, and `TooManyRelations` when the import adds more than `limit` relations. A failure changes nothing. `DuplicateKey` when two issues have one key. The same import again changes nothing. One database commit per capability call that changes something; its author is the caller. A cancelled call can still be committed: read the issue to know.",
  "audience": ["cli","socket","web"],
  input: IssueImportInput,
  output: IssueImportOutput,
  failures: [FailureCycle, FailureDuplicateKey, FailureNoCompletedStatus, FailureNoProject, FailureNotFound, FailureSelfLink, FailureTooManyRelations, FailureUnknownKey],
} as const;

export const issueLink = {
  id: "issue.link",
  "description": "Add the relation `issue <kind> target`, or remove it with `remove`. Adding a relation that exists, or removing one that does not, changes nothing. `SelfLink` when the issue is the target. A `blocks` or a `stacked-on` fails with `Cycle` when issues would wait on each other through blockers, children, ancestors and the issues they are stacked on. A new `stacked-on` fails with `BaseNotMerged` when `issue` is at the workflow's `merge` status or a later status that is not canceled, and `target` is not merged (a canceled `target` is not merged). An issue waits on its unresolved children, on its blockers and on the blockers of its ancestors, so a parent cannot block its own child. Removing a relation is how an issue stops waiting on one that stays open. One database commit per capability call that changes something; its author is the caller. A cancelled call can still be committed: read the issue to know.",
  "audience": ["cli","mcp","socket","web","webmcp"],
  input: IssueLinkInput,
  output: IssueLinkOutput,
  failures: [FailureBaseNotMerged, FailureCycle, FailureNotFound, FailureSelfLink2],
} as const;

export const issueList = {
  id: "issue.list",
  "description": "List issues of every project that match every filter given, by order. `where` filters on the fields of an issue's summary that the store holds, such as `project`, `status`, `category`, `priority`, `parent` and `labels`, in the store's query. With `asOf`, the board as it was then. Changes nothing.",
  "readOnly": true,
  "audience": ["cli","mcp","socket","web","webmcp"],
  input: IssueListInput,
  output: IssueListOutput,
  failures: [FailureBadCursor, FailureUnknownCommit],
} as const;

export const issueReady = {
  id: "issue.ready",
  "description": "List the issues that the caller can start now: a status of the unstarted category, unclaimed, every blocker and child resolved, no ancestor blocked, and assigned to nobody or to the caller: the human, or the caller's role. The issues assigned to the caller first, then the unassigned ones; in each, most urgent first, then by order; at most `limit`. Changes nothing.",
  "readOnly": true,
  "audience": ["cli","mcp","socket"],
  input: IssueReadyInput,
  output: IssueReadyOutput,
  failures: [FailureNoProject, FailureNotFound],
} as const;

export const issueRelease = {
  id: "issue.release",
  "description": "End a claim. Releasing an unclaimed issue changes nothing. An agent cannot release an issue assigned to the human (`HumanOnly`), nor another agent's claim before review (`Held`). On either refusal, `humanWords` and `confidence` work as in `issue.update` (at `high` the claim ends and the issue moves to the workflow's `release` status; at `medium` or `low`, nothing moves and `leftForHuman` is returned with a note). The holder or the human gives the claim back: the issue moves to the workflow's `release` status with no claim, keeps its assignee, and loses a landing that its bases held back. Another agent frees a claim in review (the workflow's `review` status or a later one before `merge`): the issue keeps its status, evidence, assignee and held landing, has no claim, and gains a note by that agent naming it, the former holder, the claim's branch and worktree, and the reason; freeing a claim before review on the human's words moves the issue to `release` (ending any held landing) and writes that note plus the human-words note. Like every move, it fails with `BaseNotMerged` when it would put the issue at the `merge` status or later while an issue it is stacked on is not merged. One database commit per capability call that changes something; its author is the caller. A cancelled call can still be committed: read the issue to know.",
  "audience": ["cli","mcp","socket","web"],
  input: IssueReleaseInput,
  output: IssueSummaryAnswer,
  failures: [FailureBaseNotMerged, FailureHeld, FailureHumanOnly, FailureNotFound],
} as const;

export const issueUpdate = {
  id: "issue.update",
  "description": "Change the given fields of an issue and leave the others; `clear` empties fields; `notes` adds a note. `revision` must be the issue's current one, else `Stale` and nothing changes: read it again. `status` takes any status of the project's workflow (`UnknownStatus` otherwise), and the history records who moved it. An agent cannot change the status or the assignee of an issue assigned to the human (`HumanOnly`). Where `HumanOnly` would refuse an agent, `humanWords` and `confidence` (how sure the agent is that the words decide it) pass it at `high`, and a note quotes the words; at `medium` or `low`, a call that would change the issue changes nothing but that note, and the answer has `leftForHuman`: a success, not to retry at `high`. Every other refusal keeps its place; elsewhere the two are ignored. Only the holder or the human can change the status of a claimed issue (`Held`). A move into the workflow's `merge` status or out of the started category ends the claim; any other move keeps it, and none starts one. A move into the `merge` status, or a later status that is not canceled, fails with `BaseNotMerged` while an issue it is stacked on is not merged. A `parent` that would make a cycle of waits fails with `Cycle`. An agent finishes its own work with `issue.finish`, which records evidence. One database commit per capability call that changes something; its author is the caller. A cancelled call can still be committed: read the issue to know.",
  "audience": ["cli","mcp","socket","web","webmcp"],
  input: IssueUpdateInput,
  output: IssueSummaryAnswer,
  failures: [FailureBaseNotMerged, FailureCycle, FailureHeld, FailureHumanOnly, FailureNotFound, FailureStale, FailureUnknownStatus],
} as const;

export const issuesFinish = {
  id: "issues.finish",
  "description": "`issue.finish` on each issue of `issue`, in order, with the same evidence, in one database commit with the operation `issue.finish`. All or nothing: when `issue.finish` would fail on one issue, nothing changes and the call fails with `NotFinished`, naming that issue and giving its failure. It takes no `humanWords`: the human's words settle one issue, through `issue.finish` (`quadratique issue finish`; the short `finish` is this capability, even for one issue). One database commit per capability call that changes something; its author is the caller. A cancelled call can still be committed: read the issue to know.",
  "audience": ["cli","socket"],
  input: IssuesFinishInput,
  output: IssuesFinishOutput,
  failures: [FailureNotFinished],
} as const;

export const mcpServe = {
  id: "mcp.serve",
  "description": "Serve the MCP tools of agents over standard input and output, as a client of the server.",
  "audience": ["cli"],
} as const;

export const notificationCreate = {
  id: "notification.create",
  "description": "Create an outgoing notification sink for this hosted workspace. Hosted admin only. Destination URLs must be public HTTPS endpoints on port 443 (no HTTP, IP literals, loopback, private ranges, credentials, or fragments; Discord format requires a Discord webhook URL). At most 20 sinks per workspace (`TooManySinks`).",
  "audience": ["cli","socket"],
  input: NotificationCreateInput,
  output: NotificationSink,
  failures: [FailureAdminOnly, FailureInvalidWebhookUrl, FailureNameTaken, FailureNotFound, FailureTooManySinks],
} as const;

export const notificationDelete = {
  id: "notification.delete",
  "description": "Delete a configured outgoing notification sink immediately, removing its URL and secret from the workspace store. Hosted admin only.",
  "audience": ["cli","socket"],
  input: NotificationDeleteInput,
  output: NotificationDeleteOutput,
  failures: [FailureAdminOnly, FailureNotFound],
} as const;

export const notificationList = {
  id: "notification.list",
  "description": "List configured outgoing notification sinks for this hosted workspace. Hosted admin only. Destination URL paths, queries, and signing secrets are write-only and redacted to `urlHost` and `hasSecret`. Changes nothing.",
  "readOnly": true,
  "audience": ["cli","socket"],
  output: NotificationListOutput,
  failures: [FailureAdminOnly],
} as const;

export const notificationTest = {
  id: "notification.test",
  "description": "Send a fixed synthetic test notification to a configured sink through the normal formatter and SSRF-hardened delivery policy. Hosted admin only. Answers only `delivered` and the HTTP `status` (never response bodies or transport diagnostics).",
  "audience": ["cli","socket"],
  input: NotificationTestInput,
  output: NotificationTestOutput,
  failures: [FailureAdminOnly, FailureNotFound],
} as const;

export const notificationUpdate = {
  id: "notification.update",
  "description": "Update an existing outgoing notification sink. Hosted admin only. Omitted `url` or `secret` keeps the stored value; pass `clearSecret: true` to remove the signing secret, or `clearProject: true` to clear project scoping.",
  "audience": ["cli","socket"],
  input: NotificationUpdateInput,
  output: NotificationSink,
  failures: [FailureAdminOnly, FailureInvalidWebhookUrl, FailureNameTaken, FailureNotFound],
} as const;

export const programUpgrade = {
  id: "program.upgrade",
  "description": "Install the latest release of Quadratique over this binary. Finds the latest release with the GitHub API, downloads this platform's archive from github.com, checks it against the SHA-256 that the API gives for it, runs the new binary with --version in an empty environment, renames it over this one, and stops the server of this home if it ran the replaced file: before the rename it reads, on the home's socket, the server's generation, the file it runs and its flags, and after it asks that generation to stop. It starts no server: its warning gives the server.start command with the same flags, or says to restart the unit that ran it in the foreground. A server that runs another file is left running. Any failure before the rename leaves this binary in place. It refuses a binary inside a git working tree, an install folder that other accounts can write, a store that the release cannot open, and to run as root. When mise or cargo installed this binary, it replaces nothing and gives that manager's command. It never downgrades unless given `allow-downgrade`. Then it reads the main checkout of each project's repository, as init --dry-run does, and lists the repositories whose skill is older than the new build, with the command to run in each, and the skill files a person changed, with the command that prints the new text to merge into them. It writes into no repository. Neither `check` nor `skills` starts a server: the home's server lists the projects when it runs; otherwise the command reads the store file once, read-only.",
  "audience": ["cli"],
  input: ProgramUpgradeInput,
  output: ProgramUpgradeOutput,
} as const;

export const projectCreate = {
  id: "project.create",
  "description": "Create a project with the default workflow. When the caller is in a git repository, bind that repository and its canonical remote to it; when `remote` names another remote, bind only that remote (`RepositoryBound` when another project already holds it, `InvalidRemote` when `remote` is not a supported Git remote). With `noRemote`, bind neither, for a project with no git repository. `KeyReserved` when a project holds the key as its current or old key; with `dangerously-take-key`, the human takes the key from that project (an agent gets `HumanOnly`; refused with `ClaimsHeld` while the losing project holds claims). Writes nothing into the repository. One database commit per capability call that changes something; its author is the caller. A cancelled call can still be committed: read the project with `project.list` to know.",
  "audience": ["cli","socket","web"],
  input: ProjectCreateInput,
  output: ProjectWriteResult,
  failures: [FailureClaimsHeld, FailureHumanOnly, FailureInvalidRemote, FailureKeyReserved, FailureRepositoryBound],
} as const;

export const projectList = {
  id: "project.list",
  "description": "List every project, with its repository and workflow. Changes nothing.",
  "readOnly": true,
  "audience": ["cli","socket","web"],
  output: ProjectListOutput,
} as const;

export const projectRebind = {
  id: "project.rebind",
  "description": "Rebind a project to the caller's current git repository and canonical remote (or an explicit `--remote`), preserving `projects.bound_since` so existing claims and landings remain attributed.",
  "audience": ["cli"],
  input: ProjectRebindInput,
  output: Project,
  failures: [FailureClaimsHeld, FailureHumanOnly, FailureInvalidRemote, FailureNoWorkingCopy, FailureNotFound, FailureRepositoryBound],
} as const;

export const projectRename = {
  id: "project.rename",
  "description": "Rename a project's key so every issue id displays the new prefix, keeping the old key reserved for lookups and refs. Only the human (`HumanOnly`), and refused while issues of the project hold a claim (`ClaimsHeld`). `KeyReserved` when another project holds the new key as its current or old key; with `dangerously-take-key`, take the key from that project (refused with `ClaimsHeld` while the losing project holds claims). Writes nothing into the repository. One database commit per capability call that changes something; its author is the caller. A cancelled call can still be committed: read the project with `project.list` to know.",
  "audience": ["cli","socket","web"],
  input: ProjectRenameInput,
  output: ProjectWriteResult,
  failures: [FailureClaimsHeld, FailureHumanOnly, FailureKeyReserved, FailureNotFound],
} as const;

export const projectUpdate = {
  id: "project.update",
  "description": "Change a project: the given members, and leave the others. Only the human (`HumanOnly`). With `bindRepository`, the git repository of the caller's working directory replaces the one the project had (`NoWorkingCopy` when the caller has no working directory in a git repository; `RepositoryBound` when another project has it). With `remote`, set or update the canonical repository remote URL (`InvalidRemote` when malformed; `RepositoryBound` when another project has it). With `preserveBoundSince`, keep existing `projects.bound_since` during rebind so prior claims and landings stay attributed. A new repository (unless binding an initial canonical remote without changing repository or default branch), changed existing remote, or new `defaultBranch` is refused while issues of the project hold a claim (`ClaimsHeld`). A new `workflow` is refused with `DuplicateStatus` or `InvalidMove` when it breaks a rule of `Workflow`, and with `StatusInUse` when issues are in a status that it drops or puts in another category: move those issues first. A new `workflow` is also refused with `MergedBeforeBase` when, under it, an issue would be at the `merge` status or later while an issue it is stacked on is not merged; a held landing whose bases all count as merged under it moves its issue to the `merge` status in the same write. Writes nothing into the repository. One database commit per capability call that changes something; its author is the caller. A cancelled call can still be committed: read the project with `project.list` to know.",
  "audience": ["cli","socket","web"],
  input: ProjectUpdateInput,
  output: Project,
  failures: [FailureClaimsHeld, FailureDuplicateStatus, FailureHumanOnly, FailureInvalidMove, FailureInvalidRemote, FailureMergedBeforeBase, FailureNoWorkingCopy, FailureNotFound, FailureRepositoryBound, FailureStatusInUse],
} as const;

export const serverPair = {
  id: "server.pair",
  "description": "A one-time link that lets one more browser into the web app (`link`, valid 60 seconds and once), with the address of the web app (`url`): the proxy origin when the server has one. When there is a desktop, it hands the opener (xdg-open, or open on macOS) a file only this account can read, which sends the browser to the link; `opened: true` means only that the opener ran and exited without an error. A browser that was let in keeps its token across restarts until server.sign-out. `NoUi` when the server runs without the web app. Starts no server.",
  "audience": ["cli"],
  output: ServerPairOutput,
  failures: [FailureNoUi],
} as const;

export const serverSignOut = {
  id: "server.sign-out",
  "description": "A new token for the web app, which signs every browser out; server.pair lets one in again. Starts no server.",
  "audience": ["cli"],
  output: ServerSignOutOutput,
} as const;

export const serverStart = {
  id: "server.start",
  "description": "Start the server of this home, the only way to start it: no other command or tool starts one. Its flags are its settings, and nothing is saved. In the background by default: the answer comes once the server serves, with `started: true` and its `pid`. Without `ui`, it listens on no TCP port, and agents and commands reach it on the socket in its data folder. With `ui`, it also serves the web app on 127.0.0.1:<ui> from its start, gives a one-time link that lets a browser in (`link`, valid 60 seconds and once) and opens it when there is a desktop (`opened`). A server that runs already with the same flags is fine: `started: false`, and no link (server.pair gives one). Without any flag, any server that runs is fine. With other flags it is refused with `RunsWithOtherSettings`: run server.stop first. A port that another program holds is `PortInUse`. Agents that are told that no server runs call this with no input.",
  "audience": ["cli","mcp"],
  input: ServerStartInput,
  output: ServerStartOutput,
  failures: [FailureAlreadyRunning, FailurePortInUse, FailureRunsWithOtherSettings],
} as const;

export const serverStatus = {
  id: "server.status",
  "description": "Whether the server of this home runs, with its `pid`, the port of its web app (`ui`), its proxy origin (`origin`), the address to open its web app at (`web`: the proxy origin when it has one, else `http://127.0.0.1:<ui>/`) and its log. Starts no server.",
  "readOnly": true,
  "audience": ["cli"],
  output: ServerStatusOutput,
} as const;

export const serverStop = {
  id: "server.stop",
  "description": "Stop the server of this home: ask it on the socket, and never signal it.",
  "audience": ["cli"],
  output: ServerStopOutput,
} as const;

export const sessionList = {
  id: "session.list",
  "description": "List active hosted browser sessions belonging to the authenticated caller.",
  "readOnly": true,
  "audience": ["cli","socket","web"],
  output: SessionListOutput,
} as const;

export const sessionRevoke = {
  id: "session.revoke",
  "description": "Revoke an active hosted browser session belonging to the authenticated caller (or any session for an admin) and immediately close live streams tied to it.",
  "audience": ["cli","socket","web"],
  input: SessionRevokeInput,
  output: SessionRevokeOutput,
  failures: [FailureNotFound],
} as const;

export const tokenCreate = {
  id: "token.create",
  "description": "Create an agent token. The server writes its value, `qdt_` and 32 random bytes in base64url, to a new file at `file` with mode 0600, and keeps only its SHA-256, with the label and the date, in `credentials.json` beside the database. The value is in no answer, output or log. `NotAbsolute` when `file` is a relative path; `InDataFolder` when its folder, with symbolic links resolved, is the server's data folder; `FileExists` when something is at `file`, which stays untouched; `LabelTaken` when a token has the label. No backend accepts a token yet.",
  "audience": ["cli","socket"],
  input: TokenCreateInput,
  output: TokenCreateOutput,
  failures: [FailureFileExists, FailureInDataFolder, FailureLabelTaken, FailureNotAbsolute],
} as const;

export const tokenList = {
  id: "token.list",
  "description": "List the agent tokens: each one's label and the moment it was created. No value and no verifier. Changes nothing.",
  "readOnly": true,
  "audience": ["cli","socket"],
  output: TokenListOutput,
} as const;

export const tokenRevoke = {
  id: "token.revoke",
  "description": "Revoke the agent token with the label: its verifier leaves `credentials.json` and the server's memory before the answer. `revoked` is false when no token had the label, and then nothing changed. The file that holds the value stays: delete it yourself.",
  "audience": ["cli","socket"],
  input: TokenRevokeInput,
  output: TokenRevokeOutput,
} as const;

export const viewDelete = {
  id: "view.delete",
  "description": "Delete a saved view. A view that no longer exists is no failure. Answers every saved view. One database commit by the caller when something changed.",
  "audience": ["web"],
  input: ViewDeleteInput,
  output: SavedViews,
} as const;

export const viewList = {
  id: "view.list",
  "description": "List the saved views of the web app, in their order, with the list's revision. Changes nothing.",
  "readOnly": true,
  "audience": ["web"],
  output: SavedViews,
} as const;

export const viewRename = {
  id: "view.rename",
  "description": "Rename a saved view. `NotFound` when no view has the id, for example after another page deleted it; else `NameTaken` when another view has the name (trimmed, in any case). Answers every saved view. One database commit by the caller when something changed.",
  "audience": ["web"],
  input: ViewRenameInput,
  output: SavedViews,
  failures: [FailureNameTaken2, FailureNotFound],
} as const;

export const viewSave = {
  id: "view.save",
  "description": "Save the filters of a page of the web app under a name. Without `replace`, a new view comes last: `NameTaken` when a view has the name (trimmed, in any case), `TooManyViews` when 100 views exist. With `replace`, that view takes the project and filters and keeps its id, name and place: `NotFound` when no view has the id, `Renamed` when its name is no longer `name` (another page renamed it). Both checks are made in the write's transaction, so a page that saw an older list never changes a view it did not mean. Answers every saved view. One database commit by the caller when something changed, and no change to any issue or project.",
  "audience": ["web"],
  input: ViewSaveInput,
  output: SavedViews,
  failures: [FailureNameTaken2, FailureNotFound, FailureRenamed, FailureTooManyViews],
} as const;

export const workspaceExport = {
  id: "workspace.export",
  "description": "Export the store at the active Quadratique home to a portable JSONL bundle (current state plus full event history). Writes to `output`, or standard output when omitted or `--output -`. Safe to run with or without a running server.",
  "readOnly": true,
  "audience": ["cli"],
  input: WorkspaceExportInput,
} as const;

export const workspaceImport = {
  id: "workspace.import",
  "description": "Import a portable JSONL bundle (from `store export` or `quadratique-migrate-doltlite`) into this home's SQLite store. Refuses while a server of this home runs, and refuses an existing SQLite store unless `force` is passed. Reads from `input`, or standard input when omitted or `--input -`.",
  "audience": ["cli"],
  input: WorkspaceImportInput,
  output: WorkspaceImportOutput,
} as const;

export const workspaceInit = {
  id: "workspace.init",
  "description": "Set up Quadratique in this git repository, or bring its setup to this build's text after an upgrade. Writes the skill to .agents/skills/quadratique/SKILL.md, adds the Quadratique line to AGENTS.md, and creates the project bound to the repository (key from `key`, else from the folder's name; default branch from `default-branch`, else the remote's HEAD, else the branch checked out in the main worktree, else main; a project that has the repository already is left alone). For a hosted workspace, set `QUADRATIQUE_WORKSPACE=<url>` on first setup after `quadratique login`: init creates the project remotely and caches its canonical remotes in `workspaces.json` so later commands auto-route without `QUADRATIQUE_WORKSPACE`; otherwise init talks to the local server (`server.start`, except with `dry-run`). Never run `server.start` for a hosted workspace. A skill file that holds the text of an earlier build is replaced with this build's; a skill file that holds any other text, which a person wrote, is left as it is. The answer says per file what was done, and its warnings name each kept file with the command that prints this build's text of it (`workspace.init-text`). Its files stay inside the repository; writes no agent configuration and makes no commit: when it wrote a setup file, or one of its own is not committed yet, it gives the commit to run.",
  "audience": ["cli"],
  input: WorkspaceInitInput,
  output: WorkspaceInitOutput,
  failures: [FailureClaimsHeld, FailureHumanOnly, FailureKeyReserved],
} as const;

export const workspaceInitText = {
  id: "workspace.init-text",
  "description": "Write this build's text of one setup file to standard output as it is (for AGENTS.md: its Quadratique line), to merge into a file that init kept. Needs no repository and no server, and writes nothing.",
  "readOnly": true,
  "audience": ["cli"],
  input: WorkspaceInitTextInput,
  output: WorkspaceInitTextOutput,
} as const;

export const workspaceInstructions = {
  id: "workspace.instructions",
  "description": "Give the command reference for agents, and who and where the caller is: its actor, project, branch and worktree. Changes nothing.",
  "readOnly": true,
  "audience": ["cli","mcp","socket"],
  output: WorkspaceInstructionsOutput,
} as const;

export const workspaceVerify = {
  id: "workspace.verify",
  "description": "Verify the SQLite store at the active Quadratique home (`PRAGMA quick_check(1)`, latest snapshot tail replay, and full event-log replay when event 1 is present). Runs read-only.",
  "readOnly": true,
  "audience": ["cli"],
  output: WorkspaceVerifyOutput,
} as const;

export const issueChanged = {
  id: "issue.changed",
  "description": "A database commit changed issues or projects. The occurrence gives the commit, its author, the new summary of each issue whose summary changed, at most 500, and the keys of the projects whose own members the commit changed: after one, read `project.list` again. Computed members count: resolving a blocker lists the issues that became ready. With `cut`, the commit changed more: read `project.list` again, and the issues with `issue.list` or the changes with `history.query` from `commit`. After an occurrence with `truncated`, occurrences were skipped: read `project.list` again, and the board with `issue.list` or the changes since the last commit seen with `history.query`. A subscription with `issue` gets only the commits that change that issue, with that issue alone in `issues` and `projects` empty; one with `project`, or with no filter, also gets the commits that change only a project. The cursor is the commit: a subscription that resumes with it gets every later commit.",
  "audience": ["cli","socket","web"],
  input: IssueChangedInput,
  payload: IssueChangedPayload,
} as const;

export const viewChanged = {
  id: "view.changed",
  "description": "A database commit changed the saved views: the occurrence gives the commit, its author and operation, and every saved view after it with the list's revision. A page that subscribes, or subscribes again after the stream ended, reads `view.list` once it is open, and keeps of the lists it gets the one with the highest revision: this event replays nothing.",
  "audience": ["web"],
  input: ViewChangedInput,
  payload: ViewChangedPayload,
} as const;

export const declarations = {
  capabilities: [authLogin, historyQuery, issueAdvance, issueClaim, issueCreate, issueFinish, issueGet, issueImport, issueLink, issueList, issueReady, issueRelease, issueUpdate, issuesFinish, mcpServe, notificationCreate, notificationDelete, notificationList, notificationTest, notificationUpdate, programUpgrade, projectCreate, projectList, projectRebind, projectRename, projectUpdate, serverPair, serverSignOut, serverStart, serverStatus, serverStop, sessionList, sessionRevoke, tokenCreate, tokenList, tokenRevoke, viewDelete, viewList, viewRename, viewSave, workspaceExport, workspaceImport, workspaceInit, workspaceInitText, workspaceInstructions, workspaceVerify],
  events: [issueChanged, viewChanged],
} as const;

export const application = {
  "title": "Quadratique",
  "description": "An issue tracker for one human and many AI agents (local server or shared hosted workspace): ready work, atomic claims, full history, and the statuses of the work after the merge.",
  "targets": {
    "cli": {
      "surfaces": [
        "cli"
      ],
      "description": "The `quadratique` command line, for the human and for agents in their worktrees. It runs its own commands (`server.*`, `workspace.*`, `auth.login`, `program.upgrade`, `mcp.serve`) in its process, and calls the local server socket or a configured hosted workspace for each other capability and event. It never starts a server: `server.start` does.",
      "options": {
        "cli": {
          "aliases": {
            "claim": {
              "capability": "issue.claim"
            },
            "close": {
              "capability": "issues.finish"
            },
            "create": {
              "capability": "issue.create"
            },
            "finish": {
              "capability": "issues.finish"
            },
            "init": {
              "capability": "workspace.init"
            },
            "init print": {
              "arguments": [
                "file"
              ],
              "capability": "workspace.init-text"
            },
            "instructions": {
              "capability": "workspace.instructions"
            },
            "issue close": {
              "capability": "issue.finish"
            },
            "issues close": {
              "capability": "issues.finish"
            },
            "login": {
              "capability": "auth.login"
            },
            "mcp": {
              "capability": "mcp.serve"
            },
            "ready": {
              "capability": "issue.ready"
            },
            "release": {
              "capability": "issue.release"
            },
            "show": {
              "capability": "issue.get"
            },
            "store export": {
              "arguments": [
                "output"
              ],
              "capability": "workspace.export"
            },
            "store import": {
              "arguments": [
                "input"
              ],
              "capability": "workspace.import"
            },
            "store verify": {
              "capability": "workspace.verify"
            },
            "upgrade": {
              "capability": "program.upgrade"
            }
          },
          "default": "ready"
        }
      }
    },
    "mcp": {
      "surfaces": [
        "mcp"
      ],
      "description": "Coding agents, through the MCP server that `quadratique mcp` starts: the agent interface, to find work, claim it, record it, finish it with evidence, and read the history. The MCP server runs `server.start` itself, and calls the server for each other tool."
    },
    "socket": {
      "surfaces": [
        "http"
      ],
      "description": "The server's routes on its Unix socket, for the `quadratique` command line and the MCP server of `quadratique mcp`: each capability and event that the server runs for them."
    },
    "web": {
      "surfaces": [
        "typescript",
        "http"
      ],
      "description": "The web app of the human, through its TypeScript core."
    },
    "webmcp": {
      "surfaces": [
        "webmcp",
        "http"
      ],
      "description": "Agents in the browser, through WebMCP tools of the web app. They act for the human, as the agent `browser`."
    }
  }
} as const;
