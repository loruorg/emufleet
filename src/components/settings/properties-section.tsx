"use client";

/**
 * The property inspector: a read-mostly surface over hundreds of `getprop`
 * values, where search is the way in.
 *
 * Two things make it work at 541 properties in a 300px column. The backend
 * filters (the query matches a key OR a value, which is how you find the
 * property holding a string you can see on screen), and the list is
 * virtualised, so only the visible rows exist in the DOM and scrolling a
 * thousand-row answer stays smooth.
 *
 * Writability is not a decoration. `ro.` properties are written once at boot
 * and nothing, root included, can change them afterwards, so the row says
 * read-only rather than offering an edit that would fail. Only `debug.`,
 * `log.tag.` and `persist.log.tag.` are settable by the shell user — measured
 * prefix by prefix on a live device, which is why `persist.debug.` is refused
 * even though `debug.` is allowed.
 */

import { invoke } from "@tauri-apps/api/core";
import type { TFunction } from "i18next";
import { motion } from "motion/react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { Search } from "@/components/icons";
import {
  Empty,
  Failed,
  Note,
  QuietAction,
  Segmented,
  Waiting,
} from "@/components/settings/primitives";
import { createKeyedStore } from "@/components/settings/signals";
import {
  inspectorSections,
  SECTION_BAND,
} from "@/components/shell/shell-context";
import { NO_VALUE } from "@/lib/format";
import { useChangeFlash, useTransitionFor } from "@/lib/motion";
import { showErrorToast, showSuccessToast } from "@/lib/toast-utils";
import { cn } from "@/lib/utils";
import type { Device } from "@/types/device";
import type {
  PropertyEntry,
  PropertyFilter,
  PropertySnapshot,
} from "@/types/devsettings";

/**
 * Row height and viewport, in px. Both fixed, which is what lets it window.
 * A row is two lines (the key, then its value under it), because a phone-width
 * column cannot hold a long key and a long value side by side.
 */
const ROW = 48;
const VIEWPORT = 432;
const OVERSCAN = 4;

const totals = createKeyedStore<number>();

export function usePropertiesSection(t: TFunction) {
  inspectorSections.useRegister(
    [
      {
        id: "settings.properties",
        order: SECTION_BAND.advanced + 3,
        title: t("settings.props.title"),
        summary: (device) => <PropertiesSummary device={device} />,
        render: (device) => <PropertiesBody device={device} t={t} />,
      },
    ],
    [t],
  );
}

function PropertiesSummary({ device }: { device: Device }) {
  const total = totals.useValue(device.id);
  const fresh = useChangeFlash(total);
  if (total === null) return <span className="text-muted">{NO_VALUE}</span>;
  return (
    <span
      className={cn(
        "transition-colors duration-200",
        fresh ? "text-ink" : "text-muted",
      )}
    >
      {total}
    </span>
  );
}

function PropertiesBody({ device, t }: { device: Device; t: TFunction }) {
  const running = device.status === "running";
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<PropertyFilter>("all");
  const [snapshot, setSnapshot] = useState<PropertySnapshot | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [editing, setEditing] = useState<string | null>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [changed, setChanged] = useState<string | null>(null);

  const load = useCallback(
    async (text: string, kind: PropertyFilter) => {
      if (!running) return;
      setLoading(true);
      setError(null);
      try {
        const next = await invoke<PropertySnapshot>("list_properties", {
          id: device.id,
          query: text,
          filter: kind,
        });
        setSnapshot(next);
        totals.set(device.id, next.total);
      } catch (reason) {
        setError(String(reason));
      } finally {
        setLoading(false);
      }
    },
    [device.id, running],
  );

  // One debounced read per pause in typing, never one per keystroke: the call
  // behind it is a full `getprop` over adb.
  useEffect(() => {
    const id = window.setTimeout(() => void load(query, filter), 220);
    return () => window.clearTimeout(id);
  }, [query, filter, load]);

  const entries = useMemo(() => snapshot?.entries ?? [], [snapshot]);
  const first = Math.max(0, Math.floor(scrollTop / ROW) - OVERSCAN);
  const last = Math.min(
    entries.length,
    Math.ceil((scrollTop + VIEWPORT) / ROW) + OVERSCAN,
  );
  const visible = entries.slice(first, last);

  const commit = useCallback(
    async (key: string, value: string) => {
      try {
        const entry = await invoke<PropertyEntry>("set_property", {
          id: device.id,
          key,
          value,
        });
        setSnapshot((prev) =>
          prev
            ? {
                ...prev,
                entries: prev.entries.map((row) =>
                  row.key === entry.key ? entry : row,
                ),
              }
            : prev,
        );
        setEditing(null);
        setChanged(entry.key);
        showSuccessToast(
          t("settings.props.saved", { key: entry.key, value: entry.value }),
        );
      } catch (reason) {
        showErrorToast(t("settings.props.saveFailed", { key }), String(reason));
      }
    },
    [device.id, t],
  );

  if (!running) {
    return (
      <Empty>
        {t("settings.state.notRunning", { name: device.display_name })}
      </Empty>
    );
  }

  return (
    <div className="flex flex-col gap-2.5">
      <div className="bg-sunken flex h-11 items-center gap-2 rounded-md pl-3.5 focus-within:shadow-[inset_0_0_0_1.5px_var(--muted)]">
        <span className="text-muted flex shrink-0 items-center">
          <Search className="size-4" />
        </span>
        <label className="sr-only" htmlFor="props-search">
          {t("settings.props.search")}
        </label>
        <input
          id="props-search"
          type="search"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          placeholder={t("settings.props.searchPlaceholder")}
          className="text-ink placeholder:text-muted font-data h-full min-w-0 flex-1 bg-transparent pr-3.5 text-sm outline-none"
        />
      </div>

      <div className="flex items-center justify-between gap-3">
        <Segmented<PropertyFilter>
          label={t("settings.props.search")}
          value={filter}
          options={[
            { value: "all", label: t("settings.props.all") },
            { value: "editableOnly", label: t("settings.props.editableOnly") },
          ]}
          onChange={setFilter}
          layoutId="emufleet-settings-props-filter"
          fit
        />
        {snapshot ? (
          <span className="font-data text-muted shrink-0 text-xs">
            {t("settings.props.count", {
              matched: snapshot.matched,
              total: snapshot.total,
            })}
          </span>
        ) : null}
      </div>

      {error ? (
        <Failed
          title={t("settings.props.failed")}
          detail={error}
          action={t("settings.state.retry")}
          onAction={() => void load(query, filter)}
        />
      ) : !snapshot ? (
        <Waiting>{t("settings.props.reading")}</Waiting>
      ) : entries.length === 0 ? (
        <Empty>
          {query.length > 0
            ? t("settings.props.empty", { query })
            : t("settings.props.emptyAll")}
        </Empty>
      ) : (
        <div
          onScroll={(event) => setScrollTop(event.currentTarget.scrollTop)}
          style={{ height: VIEWPORT }}
          className="bg-ground relative overflow-y-auto overscroll-contain rounded-md"
        >
          <div style={{ height: entries.length * ROW }} className="relative">
            {visible.map((entry, index) => (
              <PropertyRow
                key={entry.key}
                entry={entry}
                top={(first + index) * ROW}
                editing={editing === entry.key}
                justChanged={changed === entry.key}
                onEdit={() => setEditing(entry.key)}
                onCancel={() => setEditing(null)}
                onCommit={(value) => void commit(entry.key, value)}
                t={t}
              />
            ))}
          </div>
        </div>
      )}

      {snapshot?.truncated ? (
        <Note tone="var(--booting-ink)">
          {t("settings.props.truncated", { count: entries.length })}
        </Note>
      ) : null}
      {loading && snapshot ? <Note>{t("settings.state.loading")}</Note> : null}
    </div>
  );
}

function PropertyRow({
  entry,
  top,
  editing,
  justChanged,
  onEdit,
  onCancel,
  onCommit,
  t,
}: {
  entry: PropertyEntry;
  top: number;
  editing: boolean;
  justChanged: boolean;
  onEdit: () => void;
  onCancel: () => void;
  onCommit: (value: string) => void;
  t: TFunction;
}) {
  const [draft, setDraft] = useState(entry.value);
  const input = useRef<HTMLInputElement | null>(null);
  const transition = useTransitionFor("state");
  const fresh = useChangeFlash(entry.value, 900);
  const settable = entry.writability === "settable";

  useEffect(() => {
    if (editing) {
      setDraft(entry.value);
      input.current?.focus();
      input.current?.select();
    }
  }, [editing, entry.value]);

  const reason =
    entry.writability === "readOnly"
      ? t("settings.props.readOnly")
      : entry.writability === "needsRoot"
        ? t("settings.props.needsRoot")
        : t("settings.props.settable");

  if (editing) {
    return (
      <form
        style={{ top, height: ROW }}
        className="absolute inset-x-0 flex items-center gap-1 px-1.5"
        onSubmit={(event) => {
          event.preventDefault();
          onCommit(draft);
        }}
      >
        <input
          ref={input}
          value={draft}
          onChange={(event) => setDraft(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Escape") {
              event.preventDefault();
              onCancel();
            }
          }}
          aria-label={t("settings.props.edit", { key: entry.key })}
          className="bg-well text-ink font-data h-9 min-w-0 flex-1 rounded-md px-2.5 text-xs outline-none focus:shadow-[inset_0_0_0_1.5px_var(--muted)]"
        />
        <QuietAction type="submit">{t("settings.props.save")}</QuietAction>
        <QuietAction onClick={onCancel}>
          {t("settings.props.cancel")}
        </QuietAction>
      </form>
    );
  }

  const body = (
    <>
      <span className="font-data text-ink block truncate text-xs leading-4">
        {entry.key}
      </span>
      <motion.span
        className="font-data block truncate text-xs leading-4"
        initial={false}
        animate={{
          color: fresh || justChanged ? "var(--running-ink)" : "var(--muted)",
        }}
        transition={transition}
      >
        {entry.value === "" ? NO_VALUE : entry.value.replace(/\n+/g, " ")}
      </motion.span>
    </>
  );

  if (!settable) {
    return (
      <div
        style={{ top, height: ROW }}
        title={`${entry.key} = ${entry.value}\n${reason}`}
        className="absolute inset-x-0 flex flex-col justify-center gap-0.5 px-3.5"
      >
        {body}
      </div>
    );
  }

  return (
    <button
      type="button"
      onClick={onEdit}
      style={{ top, height: ROW }}
      title={`${entry.key} = ${entry.value}\n${reason}`}
      className="hover:bg-raised active:bg-raised absolute inset-x-0 flex cursor-pointer flex-col justify-center gap-0.5 px-3.5 text-left transition-colors duration-150 outline-none"
    >
      {body}
    </button>
  );
}
