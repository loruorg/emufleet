"use client";

import { useRef } from "react";
import { useTranslation } from "react-i18next";

import { Close, Search } from "@/components/icons";
import { cn } from "@/lib/utils";

/** A field with a glass in it and a mark that empties it. */
export function SearchField({
  value,
  onChange,
  label,
  autoFocus,
  className,
  ...props
}: Omit<React.ComponentProps<"input">, "value" | "onChange"> & {
  value: string;
  onChange: (text: string) => void;
  label: string;
}) {
  const { t } = useTranslation();
  const field = useRef<HTMLInputElement>(null);
  return (
    <div className={cn("relative pt-1", className)}>
      <Search className="text-muted pointer-events-none absolute top-4 left-3.5 size-5" />
      <input
        ref={field}
        type="text"
        enterKeyHint="search"
        autoComplete="off"
        autoCorrect="off"
        spellCheck={false}
        // biome-ignore lint/a11y/noAutofocus: the screen is there to search.
        autoFocus={autoFocus}
        value={value}
        aria-label={label}
        placeholder={label}
        onChange={(event) => onChange(event.target.value)}
        className="bg-raised text-ink placeholder:text-muted h-11 w-full min-w-0 rounded-md pr-11 pl-11 text-base outline-none"
        {...props}
      />
      {value ? (
        <button
          type="button"
          aria-label={t("phones.clear")}
          onClick={() => {
            onChange("");
            field.current?.focus();
          }}
          className="pill text-muted hover:text-ink absolute top-2 right-1 grid size-9 place-items-center rounded-full"
        >
          <Close className="size-4" />
        </button>
      ) : null}
    </div>
  );
}
