"use client";

import { useTranslation } from "react-i18next";

import { SelectMark } from "@/components/phone/screen";
import { CheckMark } from "@/components/routes/marks";
import {
  addressOf,
  checkForm,
  checkReadout,
  PROTOCOL_NAME,
} from "@/components/routes/model";
import { useChangeFlash } from "@/lib/motion";
import { cn } from "@/lib/utils";
import type { RouteEntry } from "@/types/egress";

/**
 * One saved route in a list: its check mark, its name, protocol and
 * address, the last check (exit country and latency, or the error), and how
 * many devices use it. In select mode the mark becomes a select ring.
 */
export function RouteRow({
  route,
  devices,
  checking,
  queued,
  checkError,
  selecting = false,
  selected = false,
  onPress,
  className,
  style,
}: {
  route: RouteEntry;
  /** How many devices use the route. */
  devices: number;
  checking: boolean;
  queued: boolean;
  /** A check that could not run at all. */
  checkError?: string | null;
  selecting?: boolean;
  selected?: boolean;
  onPress: () => void;
  className?: string;
  style?: React.CSSProperties;
}) {
  const { t } = useTranslation();
  const check = route.lastCheck;
  const form = checkForm(check, checking, queued);
  const fresh = useChangeFlash(check?.at ?? null, 600);
  const error =
    checkError ?? (check && !check.ok ? (check.error ?? null) : null);
  const readout = checking
    ? t("routes.check.running")
    : queued
      ? t("routes.check.queued")
      : checkReadout(check, t);

  return (
    <button
      type="button"
      data-pressable
      onClick={onPress}
      aria-pressed={selecting ? selected : undefined}
      className={cn(
        "group-row flex min-h-14 w-full items-center gap-3 px-4 py-2.5 text-left",
        className,
      )}
      style={style}
    >
      <span className="text-ink grid size-7 shrink-0 place-items-center">
        {selecting ? <SelectMark on={selected} /> : <CheckMark form={form} />}
      </span>
      <span className="min-w-0 flex-1">
        <span className="text-ink block truncate text-base leading-5">
          {route.name}
        </span>
        <span className="font-data text-muted mt-0.5 block truncate text-xs">
          {`${PROTOCOL_NAME[route.protocol]} · ${addressOf(route)}`}
        </span>
        {error && !checking ? (
          <span className="text-muted mt-0.5 line-clamp-2 text-xs text-pretty">
            {error}
          </span>
        ) : null}
      </span>
      <span className="flex max-w-[38%] shrink-0 flex-col items-end gap-0.5 text-right">
        <span
          key={check?.at ?? "none"}
          className={cn(
            "max-w-full truncate text-xs",
            check?.ok && !checking && !queued
              ? "font-data text-ink"
              : "text-muted",
            fresh && "tick-in",
          )}
        >
          {readout}
        </span>
        {devices > 0 ? (
          <span className="text-muted text-xs">
            {t("routes.row.devices", { count: devices })}
          </span>
        ) : null}
      </span>
      {selecting ? null : (
        <svg
          viewBox="0 0 20 20"
          className="text-faint size-4 shrink-0"
          fill="none"
          stroke="currentColor"
          strokeWidth={1.8}
          strokeLinecap="round"
          strokeLinejoin="round"
          aria-hidden="true"
        >
          <path d="m7.5 4.5 5.5 5.5-5.5 5.5" />
        </svg>
      )}
    </button>
  );
}
