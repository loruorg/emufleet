"use client";

import { useEffect, useId, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";

import { Close, Download, Plus, Search } from "@/components/icons";
import {
  Group,
  Pill,
  RoundButton,
  Row,
  Screen,
} from "@/components/phone/screen";
import { CoreCard } from "@/components/routes/core-card";
import { DeleteSheet } from "@/components/routes/delete-sheet";
import { EmptyRoutes } from "@/components/routes/empty";
import { CheckGlyph, ExportGlyph } from "@/components/routes/marks";
import {
  addressOf,
  PROTOCOL_NAME,
  PROXY_PROTOCOLS,
  ROUTES,
} from "@/components/routes/model";
import { RouteRow } from "@/components/routes/row";
import {
  checkAll,
  devicesOn,
  reloadLibrary,
  runOver,
  stopCheckAll,
  useEgress,
} from "@/components/routes/store";
import { Failed, Waiting } from "@/components/settings/primitives";
import { useShell } from "@/components/shell/shell-context";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Meter, QuietAction } from "@/components/ui/states";
import type { ProxyProtocol, RouteEntry } from "@/types/egress";

type Kind = "proxy" | "vpn";

/**
 * Every saved proxy, or every VPN: search, a protocol filter, a check of the
 * whole list with each row's own progress, and a select mode for export and
 * delete.
 */
export function RouteListScreen({ kind }: { kind: Kind }) {
  const { t } = useTranslation();
  const { push } = useShell();
  const egress = useEgress();
  const [query, setQuery] = useState("");
  const [protocol, setProtocol] = useState<ProxyProtocol | "all">("all");
  const [selecting, setSelecting] = useState(false);
  const [picked, setPicked] = useState<ReadonlySet<string>>(new Set());
  const [deleting, setDeleting] = useState<string[] | null>(null);
  const field = useId();

  const library = egress.library;
  const all: RouteEntry[] = useMemo(
    () => (kind === "proxy" ? (library?.proxies ?? []) : (library?.vpns ?? [])),
    [kind, library],
  );
  const protocols = useMemo(
    () =>
      kind === "proxy"
        ? PROXY_PROTOCOLS.filter((value) =>
            all.some((route) => route.protocol === value),
          )
        : [],
    [kind, all],
  );

  // A protocol that left the list takes its filter with it.
  useEffect(() => {
    if (protocol !== "all" && !protocols.includes(protocol)) {
      setProtocol("all");
    }
  }, [protocol, protocols]);

  const shown = useMemo(() => {
    const needle = query.trim().toLowerCase();
    return all.filter((route) => {
      if (protocol !== "all" && route.protocol !== protocol) return false;
      if (!needle) return true;
      return [
        route.name,
        addressOf(route),
        PROTOCOL_NAME[route.protocol],
        route.lastCheck?.country ?? "",
        route.lastCheck?.exitIp ?? "",
        ...route.tags,
      ]
        .join(" ")
        .toLowerCase()
        .includes(needle);
    });
  }, [all, protocol, query]);

  // The selection only holds routes that still exist.
  const selected = useMemo(
    () => all.filter((route) => picked.has(route.id)).map((route) => route.id),
    [all, picked],
  );
  const allShownPicked =
    shown.length > 0 && shown.every((route) => picked.has(route.id));

  const okCount = all.filter((route) => route.lastCheck?.ok).length;
  // One run at a time: a run over the other list blocks this one's button.
  const run = runOver(egress, all);
  const anyRun = egress.run !== null;
  const filtered = shown.length !== all.length;

  const toggle = (id: string) => {
    setPicked((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const endSelect = () => {
    setSelecting(false);
    setPicked(new Set());
  };

  const add = () =>
    kind === "proxy" ? push(ROUTES.add) : push(ROUTES.import, { kind: "vpn" });

  const subtitle = !library
    ? egress.error
      ? t("routes.list.unread")
      : t("routes.list.reading")
    : all.length === 0
      ? t(`routes.list.${kind}.none`)
      : kind === "proxy"
        ? t("routes.list.summary", { count: all.length, ok: okCount })
        : t("routes.list.summaryVpn", { count: all.length, ok: okCount });

  return (
    <Screen
      title={t(`routes.list.${kind}.title`)}
      subtitle={subtitle}
      // With a search pinned under the header, the title lives in the header.
      compact={all.length > 0}
      actions={
        selecting ? (
          <Pill size="sm" tone="ghost" onClick={endSelect}>
            {t("routes.list.done")}
          </Pill>
        ) : (
          <>
            {all.length > 0 ? (
              <Pill size="sm" tone="ghost" onClick={() => setSelecting(true)}>
                {t("routes.list.select")}
              </Pill>
            ) : null}
            <RoundButton label={t(`routes.list.${kind}.add`)} onClick={add}>
              <Plus className="size-5" />
            </RoundButton>
          </>
        )
      }
      toolbar={
        all.length === 0 ? undefined : selecting ? (
          <div className="flex flex-col gap-2">
            <div className="flex min-h-8 items-center gap-2">
              <span className="text-ink flex-1 text-sm" aria-live="polite">
                {t("routes.list.selected", { count: selected.length })}
              </span>
              <QuietAction
                onClick={() =>
                  setPicked(
                    allShownPicked
                      ? new Set()
                      : new Set(shown.map((route) => route.id)),
                  )
                }
              >
                {allShownPicked
                  ? t("routes.list.selectNone")
                  : t("routes.list.selectAll")}
              </QuietAction>
            </div>
            <div className="flex gap-2">
              <Pill
                size="sm"
                disabled={selected.length === 0 || anyRun}
                onClick={() => void checkAll(selected)}
              >
                <CheckGlyph className="size-4" />
                {t("routes.list.check")}
              </Pill>
              <Pill
                size="sm"
                disabled={selected.length === 0}
                onClick={() =>
                  push(ROUTES.export, { kind, ids: selected.join(",") })
                }
              >
                <ExportGlyph className="size-4" />
                {t("routes.list.export")}
              </Pill>
              <Pill
                size="sm"
                tone="ghost"
                data-destructive=""
                className="text-muted"
                disabled={selected.length === 0}
                onClick={() => setDeleting(selected)}
              >
                {t("routes.list.delete")}
              </Pill>
            </div>
          </div>
        ) : (
          <div className="flex flex-col gap-2.5">
            <div className="bg-raised relative flex h-10 items-center rounded-full">
              <Search
                aria-hidden="true"
                className="text-muted pointer-events-none absolute left-3.5 size-4"
              />
              <label htmlFor={field} className="sr-only">
                {t(`routes.list.${kind}.search`)}
              </label>
              <input
                id={field}
                type="search"
                value={query}
                onChange={(event) => setQuery(event.target.value)}
                placeholder={t(`routes.list.${kind}.search`)}
                autoComplete="off"
                spellCheck={false}
                className="text-ink placeholder:text-muted h-full w-full rounded-full bg-transparent pr-10 pl-10 text-sm outline-none"
              />
              {query ? (
                <button
                  type="button"
                  onClick={() => setQuery("")}
                  aria-label={t("routes.list.clearSearch")}
                  className="pill text-muted hover:text-ink absolute right-1 grid size-8 place-items-center rounded-full"
                >
                  <Close className="size-4" />
                </button>
              ) : null}
            </div>
            {protocols.length > 1 ? (
              <Select
                value={protocol}
                onValueChange={(value) =>
                  setProtocol(value as ProxyProtocol | "all")
                }
              >
                <SelectTrigger
                  aria-label={t("routes.list.protocol")}
                  className="self-start"
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {(["all", ...protocols] as const).map((value) => (
                    <SelectItem key={value} value={value}>
                      {`${
                        value === "all"
                          ? t("routes.list.allProtocols")
                          : PROTOCOL_NAME[value]
                      } · ${
                        value === "all"
                          ? all.length
                          : all.filter((route) => route.protocol === value)
                              .length
                      }`}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            ) : null}
          </div>
        )
      }
    >
      <div className={all.length > 0 ? "pt-3" : undefined}>
        {!library ? (
          <div className="px-5 pb-6">
            {egress.error ? (
              <Failed
                title={t("routes.list.unread")}
                detail={egress.error}
                action={t("routes.common.retry")}
                onAction={() => void reloadLibrary()}
              />
            ) : (
              <Waiting>{t("routes.list.reading")}</Waiting>
            )}
          </div>
        ) : null}

        {kind === "proxy" ? <CoreCard /> : null}

        {library && all.length === 0 ? (
          <EmptyRoutes kind={kind} onAdd={add} />
        ) : null}

        {all.length > 0 && !selecting ? (
          <Group
            footer={
              run
                ? t("routes.list.runFooter")
                : t(`routes.list.${kind}.checkFooter`)
            }
          >
            <div className="group-row flex min-h-14 items-center gap-3 px-4 py-2.5">
              <span className="text-ink grid size-7 shrink-0 place-items-center">
                <CheckGlyph className="size-5" />
              </span>
              <span className="flex min-w-0 flex-1 flex-col gap-1.5">
                <span className="text-ink text-base leading-5">
                  {filtered
                    ? t("routes.list.checkShown", { count: shown.length })
                    : t("routes.list.checkAll")}
                </span>
                {run ? (
                  <>
                    <Meter
                      value={run.done / run.total}
                      height={4}
                      label={t("routes.list.runProgress", {
                        done: run.done,
                        total: run.total,
                      })}
                    />
                    <span className="font-data text-muted text-xs">
                      {t("routes.list.runProgress", {
                        done: run.done,
                        total: run.total,
                      })}
                    </span>
                  </>
                ) : (
                  <span className="text-muted text-xs">
                    {t("routes.list.okOf", {
                      ok: okCount,
                      count: all.length,
                    })}
                  </span>
                )}
              </span>
              {run ? (
                <Pill size="sm" onClick={stopCheckAll}>
                  {t("routes.list.stop")}
                </Pill>
              ) : (
                <Pill
                  size="sm"
                  tone="solid"
                  disabled={shown.length === 0 || anyRun}
                  onClick={() => void checkAll(shown.map((route) => route.id))}
                >
                  {t("routes.list.checkButton")}
                </Pill>
              )}
            </div>
          </Group>
        ) : null}

        {shown.length > 0 ? (
          <Group
            title={
              filtered
                ? t("routes.list.matches", { count: shown.length })
                : t(`routes.list.${kind}.title`)
            }
          >
            {shown.map((route) => (
              <RouteRow
                key={route.id}
                route={route}
                devices={devicesOn(library, route.id).length}
                checking={egress.checking.has(route.id)}
                queued={egress.queued.has(route.id)}
                checkError={egress.checkErrors[route.id] ?? null}
                selecting={selecting}
                selected={picked.has(route.id)}
                onPress={() =>
                  selecting
                    ? toggle(route.id)
                    : push(kind === "proxy" ? ROUTES.proxy : ROUTES.vpn, {
                        id: route.id,
                      })
                }
              />
            ))}
          </Group>
        ) : null}

        {all.length > 0 && shown.length === 0 ? (
          <div className="px-5 pt-2 pb-6 text-center">
            <p className="text-muted text-sm text-pretty">
              {query.trim()
                ? t("routes.list.noMatch", { query: query.trim() })
                : t("routes.list.noProtocol")}
            </p>
            <Pill
              tone="ghost"
              className="mt-3"
              onClick={() => {
                setQuery("");
                setProtocol("all");
              }}
            >
              {t("routes.list.reset")}
            </Pill>
          </div>
        ) : null}

        {library && all.length > 0 && !selecting ? (
          <Group title={t("routes.list.move")}>
            <Row
              icon={<Download className="size-5" />}
              label={t(`routes.list.${kind}.import`)}
              description={t(`routes.list.${kind}.importHint`)}
              onPress={() => push(ROUTES.import, { kind })}
            />
            <Row
              icon={<ExportGlyph className="size-5" />}
              label={t(`routes.list.${kind}.exportAll`)}
              description={t("routes.list.exportHint")}
              onPress={() => push(ROUTES.export, { kind })}
            />
          </Group>
        ) : null}
      </div>

      <DeleteSheet
        ids={deleting}
        onClose={() => setDeleting(null)}
        onDeleted={() => {
          setDeleting(null);
          endSelect();
        }}
      />
    </Screen>
  );
}
