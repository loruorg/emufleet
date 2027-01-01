"use client";

import { type KeyboardEvent, useEffect, useId, useState } from "react";

/**
 * A row whose value is a field: press it, type, and Enter or leaving the field
 * saves. Escape brings the saved text back.
 */
export function TextValue({
  label,
  value,
  onChange,
}: {
  label: string;
  value: string;
  onChange: (text: string) => void;
}) {
  const id = useId();
  const [draft, setDraft] = useState(value);
  useEffect(() => setDraft(value), [value]);

  const save = () => {
    const text = draft.trim();
    if (text && text !== value) onChange(text);
    else setDraft(value);
  };
  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Enter") event.currentTarget.blur();
    if (event.key === "Escape") {
      event.preventDefault();
      setDraft(value);
    }
  };
  return (
    <label
      htmlFor={id}
      className="group-row flex min-h-12 w-full items-center gap-4 px-4 py-1.5"
    >
      <span className="text-ink shrink-0 text-base leading-5">{label}</span>
      <input
        id={id}
        type="text"
        value={draft}
        autoComplete="off"
        spellCheck={false}
        onChange={(event) => setDraft(event.target.value)}
        onBlur={save}
        onKeyDown={onKeyDown}
        className="text-value text-ink h-9 min-w-0 flex-1 rounded-sm bg-transparent px-2.5 text-right text-base outline-none"
      />
    </label>
  );
}
