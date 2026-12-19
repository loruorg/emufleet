"use client";

/**
 * Appearance: the theme and the motion preference.
 *
 * The theme picker is a radiogroup of three miniature phones, each drawn in
 * the theme it stands for. Choosing one spreads the new theme over the window
 * as a circle growing from that phone (see `theme-reveal.ts`), or switches at
 * once where motion is reduced or the browser cannot.
 */

import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { Group } from "@/components/phone/screen";
import { MotionPreferences } from "@/components/settings/motion-preferences";
import { SettingRow } from "@/components/settings/primitives";
import {
  originOf,
  switchTheme,
  type ThemeChoice,
} from "@/components/settings/theme-reveal";
import { useTheme } from "@/components/theme-provider";
import { cn } from "@/lib/utils";

const CHOICES: readonly ThemeChoice[] = ["light", "dark", "system"];

export function AppearanceGroup() {
  const { t } = useTranslation();
  return (
    <Group title={t("settings.groups.appearance")}>
      <SettingRow label={t("settings.app.theme")}>
        <ThemePicker />
      </SettingRow>
      <MotionPreferences />
    </Group>
  );
}

function ThemePicker() {
  const { t } = useTranslation();
  const { theme, setTheme } = useTheme();
  const [mounted, setMounted] = useState(false);
  const refs = useRef<(HTMLButtonElement | null)[]>([]);

  // `next-themes` cannot know the stored theme during server render, so the
  // picker shows the app's declared default until it does. Every option is
  // rendered and operable either way; nothing waits to appear.
  useEffect(() => setMounted(true), []);
  const current: ThemeChoice = mounted
    ? theme === "light" || theme === "system"
      ? theme
      : "dark"
    : "dark";
  const index = CHOICES.indexOf(current);

  const choose = useCallback(
    (next: ThemeChoice, from: HTMLElement | null) => {
      if (next === current) return;
      switchTheme(next, setTheme, originOf(from));
    },
    [current, setTheme],
  );

  const move = (step: number) => {
    const next = (index + step + CHOICES.length) % CHOICES.length;
    const target = refs.current[next] ?? null;
    target?.focus();
    choose(CHOICES[next], target);
  };

  const onKeyDown = (event: React.KeyboardEvent) => {
    if (event.key === "ArrowRight" || event.key === "ArrowDown") {
      event.preventDefault();
      move(1);
    } else if (event.key === "ArrowLeft" || event.key === "ArrowUp") {
      event.preventDefault();
      move(-1);
    } else if (event.key === "Home") {
      event.preventDefault();
      move(-index);
    } else if (event.key === "End") {
      event.preventDefault();
      move(CHOICES.length - 1 - index);
    }
  };

  const labels: Record<ThemeChoice, string> = {
    light: t("settings.app.themeLight"),
    dark: t("settings.app.themeDark"),
    system: t("settings.app.themeSystem"),
  };

  return (
    <div
      role="radiogroup"
      aria-label={t("settings.app.themeGroup")}
      onKeyDown={onKeyDown}
      className="grid grid-cols-3 gap-2 pt-1"
    >
      {CHOICES.map((choice, position) => {
        const selected = choice === current;
        return (
          <button
            key={choice}
            ref={(node) => {
              refs.current[position] = node;
            }}
            type="button"
            role="radio"
            aria-checked={selected}
            tabIndex={selected ? 0 : -1}
            onClick={(event) => choose(choice, event.currentTarget)}
            data-selected={selected}
            className="theme-choice flex cursor-pointer flex-col items-center gap-2.5 rounded-lg py-2 outline-none"
          >
            <MiniPhone choice={choice} selected={selected} />
            <span className="flex items-center gap-1.5">
              <RadioMark selected={selected} />
              <span
                className={cn(
                  "text-sm",
                  selected ? "text-ink font-medium" : "text-muted",
                )}
              >
                {labels[choice]}
              </span>
            </span>
          </button>
        );
      })}
    </div>
  );
}

/**
 * A phone in the theme it stands for: a status line, a title and two grouped
 * rows. "System" is split on the diagonal, light over dark. The miniatures
 * keep their own fixed neutrals so each looks like its theme in either one.
 */
function MiniPhone({
  choice,
  selected,
}: {
  choice: ThemeChoice;
  selected: boolean;
}) {
  const id = `mini-split-${choice}`;
  return (
    <span
      className={cn(
        "theme-mini relative block h-[78px] w-[46px] rounded-[11px]",
        selected && "theme-mini-on",
      )}
    >
      <svg
        viewBox="0 0 46 78"
        className="block size-full overflow-visible"
        aria-hidden="true"
      >
        {choice === "system" ? (
          <>
            <defs>
              <clipPath id={id}>
                <path d="M0 0H46L0 78Z" />
              </clipPath>
            </defs>
            <MiniScreen tone="dark" />
            <g clipPath={`url(#${id})`}>
              <MiniScreen tone="light" />
            </g>
          </>
        ) : (
          <MiniScreen tone={choice} />
        )}
      </svg>
    </span>
  );
}

function MiniScreen({ tone }: { tone: "light" | "dark" }) {
  // A picture of one theme drawn inside the other: the named ramps, not the
  // theme tokens, which follow the theme on screen.
  const ramp = tone === "light" ? "paper" : "night";
  const ground = `var(--${ramp}-ground)`;
  const panel = `var(--${ramp}-${tone === "light" ? "panel" : "raised"})`;
  const ink = `var(--${ramp}-ink)`;
  const muted = `var(--${ramp}-track)`;
  return (
    <>
      <rect x="0" y="0" width="46" height="78" rx="11" fill={ground} />
      <path d="M8 9h8" stroke={ink} strokeWidth="1.5" strokeLinecap="round" />
      <path d="M8 20h18" stroke={ink} strokeWidth="2.5" strokeLinecap="round" />
      <rect x="6" y="28" width="34" height="20" rx="5" fill={panel} />
      <path
        d="M11 34.5h18M11 41.5h12"
        stroke={muted}
        strokeWidth="1.5"
        strokeLinecap="round"
      />
      <rect x="6" y="53" width="34" height="13" rx="5" fill={panel} />
      <path
        d="M11 59.5h14"
        stroke={muted}
        strokeWidth="1.5"
        strokeLinecap="round"
      />
    </>
  );
}

/** A radio drawn as one: an empty ring, or a solid disc with a check cut in. */
function RadioMark({ selected }: { selected: boolean }) {
  return (
    <svg viewBox="0 0 16 16" className="size-4 shrink-0" aria-hidden="true">
      {selected ? (
        <>
          <circle cx="8" cy="8" r="7" fill="var(--ink)" />
          <path
            d="m5 8.2 2 2 4-4.2"
            fill="none"
            stroke="var(--ground)"
            strokeWidth="1.6"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </>
      ) : (
        <circle
          cx="8"
          cy="8"
          r="6.25"
          fill="none"
          stroke="var(--faint)"
          strokeWidth="1.5"
        />
      )}
    </svg>
  );
}
