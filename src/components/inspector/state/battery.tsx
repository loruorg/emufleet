"use client";

/**
 * Battery.
 *
 * The figure is the control. Dragging the cell sets the charge, the fill
 * travels to what the device actually took, and charging is shown by form: a
 * bolt in the cell and the fill breathing on past the level, only while the
 * charger is in.
 */

import { invoke } from "@tauri-apps/api/core";
import type { TFunction } from "i18next";
import {
  type CSSProperties,
  useCallback,
  useEffect,
  useId,
  useRef,
  useState,
} from "react";

import { Figure, RowPicker, Rows } from "@/components/inspector/kit";
import {
  Live,
  SectionState,
  WriteError,
} from "@/components/inspector/state/shared";
import { Row, Switch } from "@/components/phone/screen";
import {
  batteryChannel,
  isReachable,
  useBattery,
  useWriter,
} from "@/hooks/use-device-state";
import { NO_VALUE } from "@/lib/format";
import { DURATION, useAnimatedNumber } from "@/lib/motion";
import { cn } from "@/lib/utils";
import type { Device } from "@/types/device";
import {
  type BatteryHealth,
  type BatteryPatch,
  type BatteryState,
  type BatteryStatus,
  MAX_BATTERY_CAPACITY,
  MIN_BATTERY_CAPACITY,
} from "@/types/state";

const STATUSES: BatteryStatus[] = [
  "unknown",
  "charging",
  "discharging",
  "not-charging",
  "full",
];

const HEALTHS: BatteryHealth[] = [
  "unknown",
  "good",
  "overheat",
  "dead",
  "overvoltage",
  "failure",
];

/** At or below this, discharging reads as low. Android's own low-battery mark. */
const LOW = 15;

/* -------------------------------------------------------------------------
 * Geometry: one 220 x 92 drawing. A rounded body, a nub, and an interior
 * the charge maps onto edge to edge.
 * ---------------------------------------------------------------------- */

const VIEW_W = 220;
const VIEW_H = 92;
const BODY = { x: 1.5, y: 1.5, w: 199, h: 89, r: 20 };
const NUB = { x: 204, y: 30, w: 12, h: 32, r: 5 };
const TRACK = { x: 8, y: 8, w: 186, h: 76, r: 14 };

/** `82% · charging`: what the device row needs to know at a glance. */
export function BatterySummary({
  device,
  t,
}: {
  device: Device;
  t: TFunction;
}) {
  const battery = useBattery(device);
  const value = battery.value;
  if (!value || typeof value.capacity !== "number")
    return <span>{t("deviceState.battery.summaryUnknown")}</span>;
  if (!value.present) return <span>{t("deviceState.battery.presentOff")}</span>;
  const charging = value.acOnline || value.status === "charging";
  if (charging) {
    return (
      <span>
        {t("deviceState.battery.summaryCharging", { value: value.capacity })}
      </span>
    );
  }
  if (value.capacity <= LOW) {
    return (
      <span>
        {t("deviceState.battery.summaryLow", { value: value.capacity })}
      </span>
    );
  }
  return <span>{value.capacity}%</span>;
}

export function BatteryBody({ device, t }: { device: Device; t: TFunction }) {
  const battery = useBattery(device);
  const writer = useWriter();
  const [announcement, setAnnouncement] = useState<string | null>(null);

  const value = battery.value;
  const reachable = isReachable(device);
  const locked = !reachable || writer.busy;

  const write = useCallback(
    async (
      patch: BatteryPatch,
      label: string,
      spoken: string,
    ): Promise<void> => {
      const next = await writer.run(batteryChannel, device.id, () =>
        invoke<BatteryState>("set_battery", {
          deviceId: device.id,
          battery: patch,
        }),
      );
      if (next) {
        setAnnouncement(
          t("deviceState.common.announce", { label, value: spoken }),
        );
      }
    },
    [device.id, writer, t],
  );

  return (
    <SectionState
      phase={battery.phase}
      error={battery.error}
      hasValue={value !== null}
      idleMessage={t("deviceState.common.notRunning", {
        name: device.display_name,
      })}
      loadingMessage={t("deviceState.common.loading")}
      emptyMessage={t("deviceState.battery.empty")}
      retryLabel={t("deviceState.common.retry")}
      onRetry={() => void batteryChannel.refresh(device.id)}
    >
      {value ? (
        <>
          <Live message={announcement} />

          <Cell
            state={value}
            disabled={locked}
            t={t}
            onCommit={(capacity) =>
              write(
                { capacity },
                t("deviceState.battery.level"),
                `${capacity}%`,
              )
            }
          />

          <Rows>
            <Row
              label={t("deviceState.battery.charger")}
              description={
                value.acOnline
                  ? t("deviceState.battery.chargerOn")
                  : t("deviceState.battery.chargerOff")
              }
            >
              <Switch
                checked={value.acOnline}
                disabled={locked}
                label={t("deviceState.battery.charger")}
                onChange={(next) =>
                  void write(
                    { acOnline: next },
                    t("deviceState.battery.charger"),
                    next
                      ? t("deviceState.battery.chargerOn")
                      : t("deviceState.battery.chargerOff"),
                  )
                }
              />
            </Row>
            <Row
              label={t("deviceState.battery.present")}
              description={
                value.present
                  ? t("deviceState.battery.presentOn")
                  : t("deviceState.battery.presentHelp")
              }
            >
              <Switch
                checked={value.present}
                disabled={locked}
                label={t("deviceState.battery.present")}
                onChange={(next) =>
                  void write(
                    { present: next },
                    t("deviceState.battery.present"),
                    next
                      ? t("deviceState.battery.presentOn")
                      : t("deviceState.battery.presentOff"),
                  )
                }
              />
            </Row>
            <Row label={t("deviceState.battery.status")}>
              <RowPicker<BatteryStatus>
                label={t("deviceState.battery.status")}
                value={value.status}
                disabled={locked}
                options={STATUSES.map((status) => ({
                  value: status,
                  label: t(`deviceState.battery.statusValue.${status}`),
                }))}
                onChange={(next) =>
                  void write(
                    { status: next },
                    t("deviceState.battery.status"),
                    t(`deviceState.battery.statusValue.${next}`),
                  )
                }
              />
            </Row>
            <Row label={t("deviceState.battery.health")}>
              <RowPicker<BatteryHealth>
                label={t("deviceState.battery.health")}
                value={value.health}
                disabled={locked}
                options={HEALTHS.map((health) => ({
                  value: health,
                  label: t(`deviceState.battery.healthValue.${health}`),
                }))}
                onChange={(next) =>
                  void write(
                    { health: next },
                    t("deviceState.battery.health"),
                    t(`deviceState.battery.healthValue.${next}`),
                  )
                }
              />
            </Row>
          </Rows>

          <WriteError error={writer.error} />
        </>
      ) : null}
    </SectionState>
  );
}

/* -------------------------------------------------------------------------
 * The cell
 * ---------------------------------------------------------------------- */

function Cell({
  state,
  disabled,
  onCommit,
  t,
}: {
  state: BatteryState;
  disabled: boolean;
  onCommit: (capacity: number) => Promise<void>;
  t: TFunction;
}) {
  const clipId = useId();
  // The level the user chose. It stays on screen until the write returns, so
  // the fill does not go back to the old reading and then forward again.
  const [held, setHeld] = useState<number | null>(null);
  const [dragging, setDragging] = useState(false);
  const svg = useRef<SVGSVGElement | null>(null);
  const timer = useRef<number | null>(null);
  const commits = useRef(0);

  const shown = held ?? state.capacity;
  const counted = useAnimatedNumber(shown, { duration: DURATION.state });

  const charging =
    state.present && (state.acOnline || state.status === "charging");
  const low = state.present && !charging && shown <= LOW;

  const commit = useCallback(
    async (target: number) => {
      if (timer.current !== null) window.clearTimeout(timer.current);
      timer.current = null;
      const mine = ++commits.current;
      if (target !== state.capacity) await onCommit(target);
      // A newer choice owns the fill now; this one must not clear it.
      if (commits.current === mine) setHeld(null);
    },
    [onCommit, state.capacity],
  );

  // Keys move in small steps, so they settle for a moment before the write.
  const commitSoon = useCallback(
    (next: number) => {
      if (timer.current !== null) window.clearTimeout(timer.current);
      timer.current = window.setTimeout(() => void commit(next), 420);
    },
    [commit],
  );

  useEffect(
    () => () => {
      if (timer.current !== null) window.clearTimeout(timer.current);
    },
    [],
  );

  const fromPointer = useCallback((clientX: number): number => {
    const node = svg.current;
    if (!node) return 0;
    const box = node.getBoundingClientRect();
    // The pointer maps onto the interior, not the whole drawing, so the far
    // left of the cell is genuinely 0 and the far right genuinely 100.
    const left = box.left + (TRACK.x / VIEW_W) * box.width;
    const width = (TRACK.w / VIEW_W) * box.width;
    const fraction = width > 0 ? (clientX - left) / width : 0;
    return Math.round(
      Math.max(
        MIN_BATTERY_CAPACITY,
        Math.min(MAX_BATTERY_CAPACITY, fraction * 100),
      ),
    );
  }, []);

  const onPointerDown = (event: React.PointerEvent<SVGSVGElement>) => {
    if (disabled) return;
    event.preventDefault();
    (event.target as Element).setPointerCapture?.(event.pointerId);
    setDragging(true);
    setHeld(fromPointer(event.clientX));
  };

  const onPointerMove = (event: React.PointerEvent<SVGSVGElement>) => {
    if (disabled || !dragging || event.buttons === 0) return;
    setHeld(fromPointer(event.clientX));
  };

  const onPointerUp = (event: React.PointerEvent<SVGSVGElement>) => {
    if (disabled || !dragging) return;
    setDragging(false);
    const target = fromPointer(event.clientX);
    setHeld(target);
    void commit(target);
  };

  const set = (next: number) => {
    const clamped = Math.max(
      MIN_BATTERY_CAPACITY,
      Math.min(MAX_BATTERY_CAPACITY, next),
    );
    setHeld(clamped);
    commitSoon(clamped);
  };

  const onKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    if (disabled) return;
    const step = event.shiftKey ? 10 : 1;
    const moves: Record<string, number> = {
      ArrowRight: shown + step,
      ArrowUp: shown + step,
      ArrowLeft: shown - step,
      ArrowDown: shown - step,
      PageUp: shown + 10,
      PageDown: shown - 10,
      Home: MIN_BATTERY_CAPACITY,
      End: MAX_BATTERY_CAPACITY,
    };
    const next = moves[event.key];
    if (next === undefined) return;
    event.preventDefault();
    set(next);
  };

  const fraction = state.present ? shown / 100 : 0;
  const status = !state.present
    ? t("deviceState.battery.presentOff")
    : low
      ? t("deviceState.battery.lowState")
      : t(`deviceState.battery.statusValue.${state.status}`);

  return (
    <Figure caption={t("deviceState.battery.levelHelp")}>
      <div className="flex flex-col items-center">
        <span className="flex items-baseline gap-1">
          <span className="font-data text-ink text-[2.75rem] leading-[3rem] tabular-nums">
            {state.present ? counted : NO_VALUE}
          </span>
          {state.present ? (
            <span className="text-muted text-lg">
              {t("deviceState.battery.levelUnit")}
            </span>
          ) : null}
        </span>
        <span className="text-muted flex items-center gap-1.5 text-sm">
          {charging ? (
            <svg
              viewBox="0 0 12 16"
              className="bat-bolt size-3.5 shrink-0"
              aria-hidden="true"
            >
              <path d="M7 1 2 9h4l-1 6 5-8H6l1-6Z" fill="currentColor" />
            </svg>
          ) : null}
          {status}
        </span>
      </div>

      {/* The slider is the wrapper, not the drawing: assistive tech reads a
          real range control with the whole contract — role, min, max, now,
          valuetext and keyboard — and the SVG below is only its face. */}
      <div
        role="slider"
        tabIndex={disabled ? -1 : 0}
        aria-label={t("deviceState.battery.figureLabel", { percent: shown })}
        aria-valuemin={MIN_BATTERY_CAPACITY}
        aria-valuemax={MAX_BATTERY_CAPACITY}
        aria-valuenow={shown}
        aria-valuetext={`${shown}%`}
        aria-disabled={disabled}
        onKeyDown={onKeyDown}
        className={cn(
          "bat-cell mt-2 block w-full max-w-[19rem] touch-none rounded-[1.5rem] outline-none",
          disabled ? "opacity-(--disabled)" : "cursor-ew-resize",
        )}
        data-dragging={dragging || undefined}
        data-low={low || undefined}
      >
        <svg
          ref={svg}
          viewBox={`0 0 ${VIEW_W} ${VIEW_H}`}
          aria-hidden="true"
          focusable="false"
          className="block h-auto w-full overflow-visible"
          onPointerDown={onPointerDown}
          onPointerMove={onPointerMove}
          onPointerUp={onPointerUp}
          onPointerCancel={() => {
            setDragging(false);
            setHeld(null);
          }}
        >
          <defs>
            <clipPath id={clipId}>
              <rect
                x={TRACK.x}
                y={TRACK.y}
                width={TRACK.w}
                height={TRACK.h}
                rx={TRACK.r}
              />
            </clipPath>
          </defs>

          <rect
            x={TRACK.x}
            y={TRACK.y}
            width={TRACK.w}
            height={TRACK.h}
            rx={TRACK.r}
            fill="var(--track)"
          />

          {/* Quarter marks, under the fill, so a full cell reads as solid. */}
          {state.present
            ? [0.25, 0.5, 0.75].map((at) => (
                <line
                  key={at}
                  x1={TRACK.x + TRACK.w * at}
                  x2={TRACK.x + TRACK.w * at}
                  y1={TRACK.y + 10}
                  y2={TRACK.y + TRACK.h - 10}
                  stroke="var(--hairline)"
                  strokeWidth={1.5}
                  strokeLinecap="round"
                />
              ))
            : null}

          <g clipPath={`url(#${clipId})`}>
            {/* Charging: the fill breathes on past the level and back. Only
                while the charger is in; reduced motion removes it. */}
            {charging && fraction < 1 ? (
              <rect
                x={TRACK.x + TRACK.w * fraction}
                y={TRACK.y}
                width={TRACK.w * (1 - fraction)}
                height={TRACK.h}
                className="bat-charge"
              />
            ) : null}
            {/* The level. One full-width rect scaled from the left edge, so
                the travel is a transform and the clip keeps the corners. */}
            <rect
              x={TRACK.x}
              y={TRACK.y}
              width={TRACK.w}
              height={TRACK.h}
              className="bat-fill"
              style={{ "--level": fraction } as CSSProperties}
            />
          </g>

          <rect
            x={BODY.x}
            y={BODY.y}
            width={BODY.w}
            height={BODY.h}
            rx={BODY.r}
            fill="none"
            stroke="var(--muted)"
            strokeWidth={1.5}
          />
          <rect
            x={NUB.x}
            y={NUB.y}
            width={NUB.w}
            height={NUB.h}
            rx={NUB.r}
            fill="var(--muted)"
          />

          {charging ? (
            <path
              key="bolt"
              d="M118 16 92 50h18l-8 26 28-36h-18l6-24Z"
              className="bat-bolt-cell"
            />
          ) : null}

          {/* No cell fitted: the body struck through its centre. */}
          {!state.present ? (
            <line
              x1={22}
              x2={180}
              y1={VIEW_H / 2}
              y2={VIEW_H / 2}
              stroke="var(--muted)"
              strokeWidth={1.5}
              strokeLinecap="round"
            />
          ) : null}
        </svg>
      </div>
    </Figure>
  );
}
