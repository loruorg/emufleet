/** Times of a list, as the clock of this computer shows them. */

const two = (value: number) => String(value).padStart(2, "0");

/** `2026-03-01T09:30` for a field of the kind `datetime-local`. */
export function toTimeField(at: number): string {
  const date = new Date(at);
  return `${date.getFullYear()}-${two(date.getMonth() + 1)}-${two(date.getDate())}T${two(date.getHours())}:${two(date.getMinutes())}`;
}

/** Null for a field that is not filled in. */
export function fromTimeField(text: string): number | null {
  const at = new Date(text).getTime();
  return Number.isFinite(at) ? at : null;
}

const DAY = new Intl.DateTimeFormat("en", { day: "numeric", month: "short" });
const YEAR = new Intl.DateTimeFormat("en", {
  day: "numeric",
  month: "short",
  year: "numeric",
});

/** `09:30` today, `1 Mar` this year, `1 Mar 2024` before. */
export function shortTime(at: number, now: number): string {
  const [date, today] = [new Date(at), new Date(now)];
  if (date.toDateString() === today.toDateString())
    return `${two(date.getHours())}:${two(date.getMinutes())}`;
  return (date.getFullYear() === today.getFullYear() ? DAY : YEAR).format(at);
}
