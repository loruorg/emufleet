"use client";

import { useEffect, useId, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { Close, Search } from "@/components/icons";
import {
  groupByVersion,
  tagLabel,
  versionName,
} from "@/components/images/catalogue-model";
import { useCatalogue } from "@/components/images/library-store";
import {
  imageDrawing,
  PackageDrawing,
} from "@/components/images/package-drawing";
import { LIBRARY, type LibraryFilter } from "@/components/images/view-state";
import { Group, Pill, Row, Screen } from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";
import { useDownloads } from "@/hooks/download-store";
import { formatBytes } from "@/lib/format";
import type { SystemImage } from "@/types/sdk";

const FILTERS: readonly LibraryFilter[] = ["all", "installed", "updates"];

function isFilter(value: string | undefined): value is LibraryFilter {
  return FILTERS.includes(value as LibraryFilter);
}

/**
 * Every image the repository publishes, searchable by version, level,
 * variant, ABI or package id, and narrowed to what is installed or has an
 * update.
 */
export function SearchScreen({
  initialFilter,
  initialQuery,
}: {
  initialFilter?: string;
  initialQuery?: string;
}) {
  const { t } = useTranslation();
  const { sdk, push } = useShell();
  const sdkPath = sdk?.ready ? sdk.sdk_path : null;
  const catalogue = useCatalogue(sdkPath);
  const { byPackage } = useDownloads();
  const [filter, setFilter] = useState<LibraryFilter>(
    isFilter(initialFilter) ? initialFilter : "all",
  );
  const [query, setQuery] = useState(initialQuery ?? "");
  const field = useId();
  const input = useRef<HTMLInputElement>(null);

  // Opening search is asking to type: the field takes focus once, on arrival.
  useEffect(() => {
    input.current?.focus({ preventScroll: true });
  }, []);

  const counts = useMemo(
    () => ({
      all: catalogue.images.length,
      installed: catalogue.images.filter((image) => image.installed).length,
      updates: catalogue.images.filter((image) => image.update_available)
        .length,
    }),
    [catalogue.images],
  );

  const groups = useMemo(() => {
    const needle = query.trim().toLowerCase();
    const matches = catalogue.images.filter((image) => {
      if (filter === "installed" && !image.installed) return false;
      if (filter === "updates" && !image.update_available) return false;
      if (!needle) return true;
      const version = versionName({
        key: String(image.api_major ?? image.api_level),
        major: image.api_major,
      });
      return `${version} api ${image.api_level} ${image.tag} ${tagLabel(image.tag, t)} ${image.abi} ${image.package}`
        .toLowerCase()
        .includes(needle);
    });
    return groupByVersion(matches);
  }, [catalogue.images, filter, query, t]);

  const empty =
    catalogue.state !== "ready"
      ? null
      : query.trim()
        ? t("library.search.noMatch", { query: query.trim() })
        : filter === "installed"
          ? t("library.search.noneInstalled")
          : filter === "updates"
            ? t("library.search.noUpdates")
            : t("library.home.emptyCatalogue");

  return (
    <Screen
      title={t("library.search.title")}
      compact
      toolbar={
        <div className="flex flex-col gap-2.5">
          <div className="bg-raised relative flex h-10 items-center rounded-full">
            <Search
              aria-hidden="true"
              className="text-muted pointer-events-none absolute left-3.5 size-4"
            />
            <label htmlFor={field} className="sr-only">
              {t("library.search.field")}
            </label>
            <input
              ref={input}
              id={field}
              type="search"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              placeholder={t("library.search.placeholder")}
              autoComplete="off"
              spellCheck={false}
              className="text-ink placeholder:text-muted h-full w-full rounded-full bg-transparent pr-10 pl-10 text-sm outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)]"
            />
            {query ? (
              <button
                type="button"
                onClick={() => setQuery("")}
                aria-label={t("library.search.clear")}
                className="pill text-muted hover:text-ink absolute right-1 grid size-8 place-items-center rounded-full"
              >
                <Close className="size-4" />
              </button>
            ) : null}
          </div>
          <div
            role="group"
            aria-label={t("library.search.filter")}
            className="bg-raised grid grid-cols-3 gap-0.5 rounded-full p-0.5"
          >
            {FILTERS.map((value) => (
              <button
                key={value}
                type="button"
                aria-pressed={filter === value}
                onClick={() => setFilter(value)}
                className="lib-segment text-muted hover:text-ink flex h-8 items-center justify-center gap-1.5 rounded-full text-xs font-medium"
              >
                {t(`library.search.filters.${value}`)}
                <span className="font-data tabular-nums">{counts[value]}</span>
              </button>
            ))}
          </div>
        </div>
      }
    >
      <div className="pt-3">
        {catalogue.state === "loading" ? (
          <Group>
            <Row label={t("library.home.reading")} />
          </Group>
        ) : null}

        {groups.length === 0 && empty ? (
          <div className="px-5 pt-6 text-center">
            <p className="text-muted text-sm text-pretty">{empty}</p>
            {query.trim() || filter !== "all" ? (
              <Pill
                tone="ghost"
                className="mt-3"
                onClick={() => {
                  setQuery("");
                  setFilter("all");
                }}
              >
                {t("library.search.reset")}
              </Pill>
            ) : null}
          </div>
        ) : null}

        {groups.map((group) => (
          <Group key={group.key} title={versionName(group)}>
            {group.images.map((image) => (
              <ResultRow
                key={image.package}
                image={image}
                drawing={imageDrawing(image, byPackage[image.package])}
                onOpen={() => push(LIBRARY.image, { package: image.package })}
              />
            ))}
          </Group>
        ))}
      </div>
    </Screen>
  );
}

function ResultRow({
  image,
  drawing,
  onOpen,
}: {
  image: SystemImage;
  drawing: ReturnType<typeof imageDrawing>;
  onOpen: () => void;
}) {
  const { t } = useTranslation();
  const note = image.update_available
    ? t("library.image.updateAvailable")
    : image.installed
      ? t("library.image.installed")
      : !image.installable_here
        ? t("library.image.unsupported")
        : null;
  return (
    <Row
      icon={<PackageDrawing {...drawing} size={28} />}
      label={tagLabel(image.tag, t)}
      description={[`API ${image.api_level}`, image.abi, note]
        .filter(Boolean)
        .join(" · ")}
      detail={image.size_bytes === null ? null : formatBytes(image.size_bytes)}
      onPress={onOpen}
    />
  );
}
