import { onScopeDispose, provide, shallowRef, type InjectionKey, type Ref } from "vue";

export const todayKey: InjectionKey<Ref<Date>> = Symbol("today");

export function provideToday(): void {
  const today = shallowRef(new Date());
  provide(todayKey, today);
  function schedule(): number {
    const tomorrow = new Date(today.value);
    tomorrow.setHours(24, 0, 0, 0);
    return window.setTimeout(() => {
      today.value = new Date();
      timer = schedule();
    }, tomorrow.getTime() - Date.now());
  }
  let timer = schedule();
  onScopeDispose(() => {
    clearTimeout(timer);
  });
}

const dateFormat = new Intl.DateTimeFormat("en-GB", {
  day: "numeric",
  month: "short",
  year: "numeric",
  timeZone: "UTC",
});

export function dueDate(value: string, now: Date, resolved = false) {
  const date = Date.parse(value);
  if (Number.isNaN(date)) {
    return { label: value, state: "later" };
  }
  const today = Date.UTC(now.getFullYear(), now.getMonth(), now.getDate());
  const days = (date - today) / 86_400_000;
  return {
    label: dateFormat.format(date),
    state: resolved ? "later" : days < 0 ? "overdue" : days <= 3 ? "soon" : "later",
  };
}
