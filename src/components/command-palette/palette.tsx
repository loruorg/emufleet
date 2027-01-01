"use client";

import * as DialogPrimitive from "@radix-ui/react-dialog";
import {
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { useTranslation } from "react-i18next";

import {
  type CommandContext,
  type CommandEntry,
  type CommandGroup,
  commands,
  type Match,
  rankCommands,
} from "@/components/command-palette/registry";
import { Close, Icon, Search } from "@/components/icons";
import { useShell } from "@/components/shell/shell-context";
import { useDevices } from "@/hooks/use-devices";
import { serialFor } from "@/lib/format";
import { cn } from "@/lib/utils";

const ROW = 48;

/** The order groups take when nothing is typed. A query orders by best match. */
const GROUP_ORDER: readonly CommandGroup[] = [
  "apps",
  "phones",
  "device",
  "fleet",
  "view",
  "images",
  "system",
];

interface Ranked {
  entry: CommandEntry;
  match: Match;
}

interface Section {
  group: CommandGroup;
  rows: Ranked[];
}

/**
 * The command palette: the single door to every command in the product.
 *
 * A top sheet in the phone frame: it drops from under the status bar's search
 * button, full width less 12px a side. Cmd/Ctrl-K or the search button opens
 * it, typing filters it, arrows move through every group, Enter runs, Escape
 * closes. It is always scoped to the selection, and says so in one line.
 */
export function CommandPalette() {
  const { t } = useTranslation();
  const shell = useShell();
  const entries = commands.useEntries();
  const listId = useId();

  const [query, setQuery] = useState("");
  const [cursor, setCursor] = useState(0);
  const listRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const returnFocusRef = useRef<HTMLElement | null>(null);

  // The fleet is read only while the palette is open, so a status event does
  // not render a closed palette.
  const allDevices = useDevices(shell.paletteOpen);
  const context = useMemo<CommandContext>(() => {
    const byId = new Map(allDevices.map((device) => [device.id, device]));
    const devices = shell.selectedIds.flatMap((id) => {
      const device = byId.get(id);
      return device ? [device] : [];
    });
    return {
      device: shell.selectedId ? (byId.get(shell.selectedId) ?? null) : null,
      devices,
      allDevices,
      setPane: shell.setPane,
      select: shell.select,
      setSelection: shell.setSelection,
      show: shell.show,
      refresh: shell.refresh,
      close: shell.closePalette,
    };
  }, [shell, allDevices]);

  // Commands that can run now come first; a disabled one still shows, so the
  // user learns it exists, but never takes the cursor.
  const ranked = useMemo(() => {
    const all = rankCommands(entries, query, context).slice(0, 60);
    const ready = (row: Ranked) =>
      !row.entry.enabled || row.entry.enabled(context);
    return [...all.filter(ready), ...all.filter((row) => !ready(row))];
  }, [entries, query, context]);

  // Grouped for reading; the cursor walks the flattened order, so arrows move
  // straight through one group into the next.
  const sections = useMemo<Section[]>(() => {
    const byGroup = new Map<CommandGroup, Ranked[]>();
    for (const row of ranked) {
      const list = byGroup.get(row.entry.group);
      if (list) list.push(row);
      else byGroup.set(row.entry.group, [row]);
    }
    const order =
      query.trim().length > 0
        ? [...byGroup.keys()]
        : [
            ...GROUP_ORDER.filter((group) => byGroup.has(group)),
            ...[...byGroup.keys()].filter(
              (group) => !GROUP_ORDER.includes(group),
            ),
          ];
    return order.map((group) => ({ group, rows: byGroup.get(group) ?? [] }));
  }, [ranked, query]);

  const rows = useMemo(
    () => sections.flatMap((section) => section.rows),
    [sections],
  );
  const usable = useCallback(
    (row: Ranked | undefined) =>
      Boolean(row) && (!row?.entry.enabled || row.entry.enabled(context)),
    [context],
  );
  /** The next row the cursor may stop on, walking `step` from `from`. */
  const nextUsable = useCallback(
    (from: number, step: 1 | -1) => {
      for (let hop = 1; hop <= rows.length; hop += 1) {
        const at = (from + step * hop + rows.length * hop) % rows.length;
        if (usable(rows[at])) return at;
      }
      return from;
    },
    [rows, usable],
  );
  const firstUsable = useMemo(() => {
    const at = rows.findIndex((row) => usable(row));
    return Math.max(0, at);
  }, [rows, usable]);

  useLayoutEffect(() => {
    if (shell.paletteOpen) {
      setQuery(shell.paletteSeed);
    }
  }, [shell.paletteOpen, shell.paletteSeed]);

  // A new result list, or the palette opening again, puts the cursor on the
  // first command that can run.
  useEffect(() => {
    if (shell.paletteOpen) setCursor(firstUsable);
  }, [firstUsable, shell.paletteOpen]);

  const run = useCallback(
    (row: { entry: CommandEntry }) => {
      if (row.entry.enabled && !row.entry.enabled(context)) return;
      void row.entry.run(context);
    },
    [context],
  );

  const onKeyDown = useCallback(
    (event: React.KeyboardEvent) => {
      if (rows.length === 0) return;
      if (event.key === "ArrowDown" || (event.key === "n" && event.ctrlKey)) {
        event.preventDefault();
        setCursor((prev) => nextUsable(prev, 1));
      } else if (
        event.key === "ArrowUp" ||
        (event.key === "p" && event.ctrlKey)
      ) {
        event.preventDefault();
        setCursor((prev) => nextUsable(prev, -1));
      } else if (event.key === "Home") {
        event.preventDefault();
        setCursor(firstUsable);
      } else if (event.key === "End") {
        event.preventDefault();
        setCursor(nextUsable(0, -1));
      } else if (event.key === "Enter") {
        event.preventDefault();
        const row = rows[cursor];
        if (row) run(row);
      }
    },
    [rows, cursor, run, nextUsable, firstUsable],
  );

  useEffect(() => {
    listRef.current
      ?.querySelector<HTMLElement>(`[data-index="${cursor}"]`)
      ?.scrollIntoView({ block: "nearest" });
  }, [cursor]);

  const scopeLine =
    context.devices.length > 1
      ? t("palette.scopedToMany", { count: context.devices.length })
      : context.device
        ? t("palette.scopedTo", {
            name: context.device.display_name,
            serial: serialFor(context.device.port),
          })
        : context.allDevices.length > 0
          ? t("palette.scopeNone")
          : null;

  const optionId = (index: number) => `${listId}-option-${index}`;
  let index = -1;

  return (
    <DialogPrimitive.Root
      open={shell.paletteOpen}
      onOpenChange={(open) =>
        open ? shell.openPalette() : shell.closePalette()
      }
    >
      <DialogPrimitive.Portal>
        <DialogPrimitive.Overlay
          className="fixed inset-0 z-9999"
          style={{ background: "var(--overlay)" }}
        />
        {/* This is a frequent keyboard tool. It opens and closes at once
            (docs/motion.md: palette 0ms), with no entrance, and focus moves
            at once, also when a command opens another dialog. */}
        <DialogPrimitive.Content
          data-slot="palette"
          onOpenAutoFocus={(event) => {
            returnFocusRef.current =
              document.activeElement instanceof HTMLElement
                ? document.activeElement
                : null;
            event.preventDefault();
            inputRef.current?.focus({ preventScroll: true });
          }}
          onCloseAutoFocus={(event) => {
            event.preventDefault();
            // A command may already have focused another dialog. Do not
            // let this departing palette pull focus out of that result.
            if (document.activeElement?.closest('[role="dialog"]')) return;
            const target = returnFocusRef.current;
            if (
              target?.isConnected &&
              target.getClientRects().length > 0 &&
              !target.closest("[inert]")
            ) {
              target.focus({ preventScroll: true });
            }
          }}
          onKeyDown={onKeyDown}
          className="bg-float cast fixed inset-x-3 top-[calc(var(--bar-top)+2px)] z-10000 mx-auto flex max-h-[calc(100dvh-var(--bar-top)-1.5rem)] max-w-[33.5rem] flex-col overflow-hidden rounded-xl outline-none"
        >
          <DialogPrimitive.Title className="sr-only">
            {t("palette.title")}
          </DialogPrimitive.Title>
          <DialogPrimitive.Description className="sr-only">
            {scopeLine}
          </DialogPrimitive.Description>

          <div className="shrink-0 px-2 pt-2">
            <div className="bg-well flex h-12 items-center gap-2.5 rounded-lg pr-1.5 pl-3.5">
              <Search className="text-muted size-[18px] shrink-0" />
              <input
                ref={inputRef}
                // Radix focuses this the moment the palette opens and it
                // never loses focus while the palette is up, so a ring
                // here would be permanent chrome rather than feedback.
                data-focus-ring="none"
                role="combobox"
                aria-expanded="true"
                aria-controls={listId}
                aria-autocomplete="list"
                aria-activedescendant={
                  rows.length > 0 ? optionId(cursor) : undefined
                }
                value={query}
                onChange={(event) => {
                  setQuery(event.target.value);
                  setCursor(0);
                }}
                placeholder={t("palette.placeholder")}
                aria-label={t("palette.title")}
                className="text-ink placeholder:text-muted h-full min-w-0 flex-1 bg-transparent text-base outline-none"
              />
              {query.length > 0 ? (
                <button
                  type="button"
                  onClick={() => {
                    setQuery("");
                    setCursor(0);
                    inputRef.current?.focus({ preventScroll: true });
                  }}
                  aria-label={t("palette.clear")}
                  title={t("palette.clear")}
                  className="pill text-muted hover:bg-raised hover:text-ink grid size-9 shrink-0 cursor-pointer place-items-center rounded-full outline-none"
                >
                  <Close className="size-4" />
                </button>
              ) : null}
            </div>
            <p className="text-muted truncate px-3.5 pt-2 pb-1 text-xs">
              {scopeLine}
            </p>
          </div>

          <div
            ref={listRef}
            id={listId}
            role="listbox"
            aria-label={t("palette.title")}
            className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-2 pb-2"
          >
            {rows.length === 0 ? (
              <p className="text-muted px-3.5 py-6 text-sm text-pretty">
                {t("palette.noResults", { query })}
              </p>
            ) : (
              sections.map((section) => (
                <div
                  key={section.group}
                  role="group"
                  aria-label={t(`palette.groups.${section.group}`)}
                >
                  <p
                    aria-hidden="true"
                    className="text-muted px-3.5 pt-3 pb-1 text-xs font-medium tracking-[0.06em] uppercase"
                  >
                    {t(`palette.groups.${section.group}`)}
                  </p>
                  {section.rows.map((row) => {
                    index += 1;
                    const position = index;
                    return (
                      <Row
                        key={row.entry.id}
                        id={optionId(position)}
                        entry={row.entry}
                        match={row.match}
                        index={position}
                        active={position === cursor}
                        context={context}
                        onHover={() => setCursor(position)}
                        onRun={() => run(row)}
                      />
                    );
                  })}
                </div>
              ))
            )}
          </div>
        </DialogPrimitive.Content>
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  );
}

function Row({
  id,
  entry,
  match,
  index,
  active,
  context,
  onHover,
  onRun,
}: {
  id: string;
  entry: CommandEntry;
  match: Match;
  index: number;
  active: boolean;
  context: CommandContext;
  onHover: () => void;
  onRun: () => void;
}) {
  const enabled = entry.enabled ? entry.enabled(context) : true;
  const hint = entry.hint?.(context) ?? null;

  return (
    <button
      type="button"
      id={id}
      role="option"
      aria-selected={active}
      tabIndex={-1}
      data-index={index}
      aria-disabled={!enabled}
      onPointerMove={onHover}
      onClick={onRun}
      className={cn(
        "palette-row flex w-full cursor-pointer items-center gap-3 rounded-md px-3.5 text-left outline-none",
        active ? "bg-raised text-ink" : "text-muted",
        !enabled && "cursor-not-allowed opacity-(--disabled)",
      )}
      style={{ height: ROW }}
    >
      <span
        className={cn(
          "grid size-7 shrink-0 place-items-center",
          active ? "text-ink" : "text-muted",
        )}
      >
        {entry.icon ? (
          <Icon name={entry.icon} className="size-[18px]" />
        ) : (
          <span className="block size-[18px]" />
        )}
      </span>

      <span className="text-ink min-w-0 flex-1 truncate text-base">
        <Highlight
          text={entry.title}
          positions={match.positions}
          active={active}
        />
      </span>

      {hint ? (
        <span className="font-data text-muted max-w-[40%] shrink-0 truncate text-xs">
          {hint}
        </span>
      ) : null}

      {active ? (
        <span aria-hidden="true" className="text-faint shrink-0 text-xs">
          ↵
        </span>
      ) : null}
    </button>
  );
}

/**
 * Matched characters step up in value and weight; the rest step down. Tonal
 * emphasis, never a colour pop.
 */
function Highlight({
  text,
  positions,
  active,
}: {
  text: string;
  positions: number[];
  active: boolean;
}) {
  if (positions.length === 0) return <>{text}</>;
  const hit = new Set(positions);
  return (
    <>
      {[...text].map((char, index) => (
        <span
          // The string is static, so the character position IS the identity.
          key={index}
          className={
            hit.has(index)
              ? "text-ink font-semibold"
              : active
                ? "text-ink"
                : "text-muted"
          }
        >
          {char}
        </span>
      ))}
    </>
  );
}
