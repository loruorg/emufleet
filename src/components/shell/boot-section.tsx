"use client";

import type { TFunction } from "i18next";
import { useEffect, useMemo, useState } from "react";

import {
  BARRIER_KEYS,
  BARRIERS,
  barrierStates,
  stalledIndex,
} from "@/components/fleet-strip/barriers";
import { Body, Rows } from "@/components/inspector/kit";
import {
  inspectorSections,
  SECTION_BAND,
} from "@/components/shell/shell-context";
import { useBootReport } from "@/hooks/use-devices";
import { elapsedSince, formatElapsed } from "@/lib/format";
import { cn } from "@/lib/utils";
import type { Device } from "@/types/device";

/**
 * The shell's own device section: the four boot barriers, named.
 *
 * The live screen on the device screen shows only the barrier in progress.
 * This names all four in the order a boot crosses them, says which one the
 * backend reports as stuck (`stalled_at`), and counts the time spent. It is
 * on the device screen only while there is a boot to explain: booting, or
 * failed.
 */
export function useBootSection(t: TFunction) {
  inspectorSections.useRegister(
    [
      {
        // Sorts ahead of "device.identity", which shares the band's first slot.
        id: "boot.ladder",
        order: SECTION_BAND.identity,
        title: t("inspector.boot.title"),
        visible: (device) =>
          device.status === "booting" ||
          device.status === "not_responding" ||
          device.status === "error",
        summary: (device) => <BootSummary device={device} t={t} />,
        render: (device) => <BootBody device={device} t={t} />,
      },
    ],
    [t],
  );
}

function BootSummary({ device, t }: { device: Device; t: TFunction }) {
  const event = useBootReport(device.id);
  if (stalledIndex(event) >= 0)
    return <span>{t("inspector.boot.stalled")}</span>;
  if (device.status === "error" || device.status === "not_responding")
    return <span>{t(`common.status.${device.status}`)}</span>;
  const passed = barrierStates(event, device.status).filter(Boolean).length;
  return <span>{passed}/4</span>;
}

function BootBody({ device, t }: { device: Device; t: TFunction }) {
  const event = useBootReport(device.id);
  const passed = barrierStates(event, device.status);
  const stalled = stalledIndex(event);
  const elapsed = useElapsed(
    device.status === "booting" ? device.boot_started_at : null,
  );
  // The barrier being worked on: the first one not yet crossed.
  const current = device.status === "booting" ? passed.indexOf(false) : -1;
  const count = passed.filter(Boolean).length;

  return (
    <Body>
      {device.status === "booting" && elapsed !== null ? (
        <p className="flex flex-col items-center gap-0.5">
          <span className="font-data text-ink text-[2.5rem] leading-[2.75rem]">
            {formatElapsed(elapsed)}
          </span>
          <span className="text-muted text-xs">
            {t("sections.boot.counted", { count, total: BARRIERS.length })}
          </span>
        </p>
      ) : null}

      {(device.status === "error" || device.status === "not_responding") &&
      device.error_message ? (
        <p
          role="alert"
          className="text-sm text-pretty whitespace-pre-line"
          style={{ color: "var(--error-ink)" }}
        >
          {device.error_message}
        </p>
      ) : null}

      <Rows label={t("inspector.boot.title")}>
        <ol>
          {BARRIERS.map((barrier, index) => {
            const isPassed = passed[index];
            const isStalled = index === stalled;
            const isCurrent = index === current && !isStalled;
            const state = isStalled
              ? t("inspector.boot.stalled")
              : isPassed
                ? t("inspector.boot.passed")
                : t("inspector.boot.waiting");
            return (
              <li
                key={barrier}
                data-passed={isPassed}
                className="group-row relative flex min-h-12 items-center gap-3 px-4 py-2"
              >
                <BarrierNode
                  passed={isPassed}
                  stalled={isStalled}
                  current={isCurrent}
                  first={index === 0}
                  last={index === BARRIERS.length - 1}
                  linkIn={index > 0 && passed[index - 1] && isPassed}
                  linkOut={isPassed && passed[index + 1] === true}
                />
                <span
                  className={cn(
                    "font-data min-w-0 flex-1 truncate text-sm",
                    isPassed || isCurrent ? "text-ink" : "text-muted",
                  )}
                >
                  {t(BARRIER_KEYS[barrier])}
                </span>
                <span
                  className="shrink-0 text-xs"
                  style={{
                    color: isStalled ? "var(--error-ink)" : "var(--muted)",
                  }}
                >
                  {state}
                </span>
              </li>
            );
          })}
        </ol>
      </Rows>
    </Body>
  );
}

/**
 * One node on the ladder's spine. Crossed is a solid disc, the one in progress
 * is a ring that fills from a sweep, waiting is an empty ring, stalled is a
 * ring struck through. The spine segment into a node fills once both ends are
 * crossed, so the line climbs as the boot does.
 */
function BarrierNode({
  passed,
  stalled,
  current,
  first,
  last,
  linkIn,
  linkOut,
}: {
  passed: boolean;
  stalled: boolean;
  current: boolean;
  first: boolean;
  last: boolean;
  /** The spine from the node above is crossed at both ends. */
  linkIn: boolean;
  /** The spine to the node below is crossed at both ends. */
  linkOut: boolean;
}) {
  return (
    <span
      aria-hidden="true"
      className="relative grid size-7 shrink-0 place-items-center self-stretch"
    >
      {first ? null : (
        <span
          className="boot-link absolute -top-2 left-1/2 h-[calc(50%+0.5rem-7px)] w-[1.5px] -translate-x-1/2"
          data-on={linkIn}
        />
      )}
      {last ? null : (
        <span
          className="boot-link absolute -bottom-2 left-1/2 h-[calc(50%+0.5rem-7px)] w-[1.5px] -translate-x-1/2"
          data-on={linkOut}
        />
      )}
      <svg
        viewBox="0 0 14 14"
        aria-hidden="true"
        className="text-ink size-3.5 overflow-visible"
      >
        {current ? (
          <circle
            cx="7"
            cy="7"
            r="5.25"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.5"
            strokeDasharray="8 25"
            className="boot-node-spin"
          />
        ) : null}
        <circle
          cx="7"
          cy="7"
          r="5.25"
          fill={passed ? "currentColor" : "none"}
          stroke={current ? "var(--track)" : "currentColor"}
          strokeWidth="1.5"
          className="boot-node"
          opacity={passed || current || stalled ? 1 : 0.45}
        />
        {stalled ? (
          <path
            d="M3 11 11 3"
            stroke="currentColor"
            strokeWidth="1.5"
            strokeLinecap="round"
          />
        ) : null}
      </svg>
    </span>
  );
}

function useElapsed(startedAt: string | null): number | null {
  const [now, setNow] = useState(() => Date.now());

  useEffect(() => {
    if (!startedAt) return;
    const id = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, [startedAt]);

  return useMemo(() => {
    void now;
    return elapsedSince(startedAt);
  }, [startedAt, now]);
}
