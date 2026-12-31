import { expect, test } from "vitest";

import { dueDate } from "./due.ts";

test("dates use the local calendar day, including today and the next three days across New Year", () => {
  const now = new Date(2026, 11, 31, 23, 59);
  expect(dueDate("2026-12-30", now)).toEqual({ label: "30 Dec 2026", state: "overdue" });
  expect(dueDate("2026-12-31", now).state).toBe("soon");
  expect(dueDate("2027-01-03", now)).toEqual({ label: "3 Jan 2027", state: "soon" });
  expect(dueDate("2027-01-04", now).state).toBe("later");
  expect(dueDate("2026-12-30", now, true)).toEqual({ label: "30 Dec 2026", state: "later" });
});
