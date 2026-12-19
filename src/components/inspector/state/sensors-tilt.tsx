"use client";

/**
 * The tilt pad: drag a puck to set the acceleration vector.
 *
 * The vector keeps the length of one g. The puck sets X and Y, and Z follows
 * with the sign of the face: face up is positive, face down negative. Values
 * go to the device while the puck moves, one write at a time for each device,
 * newest value first. When the drag ends, the dials show what the device read
 * back.
 */

import { invoke } from "@tauri-apps/api/core";
import type { TFunction } from "i18next";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Dial, Figure, Segmented } from "@/components/inspector/kit";
import { createLatestWriter } from "@/components/inspector/state/latest-write";
import { WriteError } from "@/components/inspector/state/shared";
import { errorText } from "@/hooks/use-device-state";
import { cn } from "@/lib/utils";
import type { Device } from "@/types/device";
import type { DeviceSensors, SensorReading } from "@/types/sensors";

/** One g, in m/s². The pad keeps the vector at this length. */
export const G = 9.81;

type Vector = [number, number, number];
type Face = "up" | "down";

const PAD = 120;
/** Dead centre of a 120-unit square. Measured, not assumed. */
const PAD_MID = PAD / 2;
const PAD_R = 46;

/** The shortest time between two tilt writes to one device. */
const TILT_GAP_MS = 50;

/** One writer for the app, so two pads on one device share one lane. */
const tiltWriter = createLatestWriter<
  { name: string; values: Vector },
  SensorReading
>(
  (deviceId, { name, values }) =>
    invoke<SensorReading>("set_sensor", { deviceId, name, values }),
  TILT_GAP_MS,
);

/** The first three values of a reading, or null when it has fewer. */
function asVector(values: number[] | undefined): Vector | null {
  if (!Array.isArray(values) || values.length < 3) return null;
  const [x, y, z] = values;
  return [x, y, z].every(Number.isFinite) ? [x, y, z] : null;
}

/** Pad coordinates, clamped to the unit circle, to a vector of one g. */
function fromUnit(nx: number, ny: number, face: Face): Vector {
  const length = Math.hypot(nx, ny);
  const [cx, cy] = length > 1 ? [nx / length, ny / length] : [nx, ny];
  const x = cx * G;
  const y = cy * G;
  const z = Math.sqrt(Math.max(0, G * G - x * x - y * y));
  return [x, y, face === "down" ? -z : z];
}

export function TiltPad({
  device,
  sensors,
  reachable,
  onSpeak,
  t,
}: {
  device: Device;
  sensors: DeviceSensors;
  reachable: boolean;
  onSpeak: (label: string, value: string) => void;
  t: TFunction;
}) {
  const svg = useRef<SVGSVGElement | null>(null);
  const info = useMemo(
    () =>
      sensors.sensors.find((sensor) => sensor.name === "acceleration") ??
      sensors.sensors.find(
        (sensor) => sensor.name.startsWith("acceleration") && sensor.enabled,
      ) ??
      null,
    [sensors],
  );

  const [vector, setVector] = useState<Vector>([0, G, 0]);
  const [face, setFace] = useState<Face>("up");
  const [dragging, setDragging] = useState(false);
  const [error, setError] = useState<string | null>(null);
  /** Read in write callbacks, which outlive the render that sent them. */
  const draggingNow = useRef(false);
  const latest = useRef(0);
  const live = useRef(true);

  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);

  /** Show what the device reports. */
  const show = useCallback((reported: Vector) => {
    setVector(reported);
    // On the rim Z is 0 and says nothing about the face, so keep it.
    setFace((was) => (reported[2] < 0 ? "down" : reported[2] > 0 ? "up" : was));
  }, []);

  // Seed from the device, so the puck starts where the guest is.
  useEffect(() => {
    if (!reachable || !info?.enabled) return;
    let current = true;
    invoke<SensorReading>("get_sensor", {
      deviceId: device.id,
      name: info.name,
    })
      .then((reading) => {
        const reported = asVector(reading?.values);
        if (current && reported) show(reported);
      })
      .catch(() => undefined);
    return () => {
      current = false;
    };
  }, [device.id, info?.name, info?.enabled, reachable, show]);

  const disabled = !reachable || !info?.enabled;

  const send = useCallback(
    (next: Vector) => {
      if (!info) return;
      latest.current += 1;
      const id = latest.current;
      void tiltWriter
        .send(device.id, { name: info.name, values: next })
        .then((settled) => {
          if (!live.current || id !== latest.current) return;
          if (!settled.ok) {
            setError(errorText(settled.error));
            return;
          }
          setError(null);
          // Mid-drag the puck stays under the pointer; the answer to the
          // last value lands when the drag ends.
          const reported = asVector(settled.value?.values);
          if (draggingNow.current || !reported) return;
          show(reported);
          onSpeak(
            t("deviceState.sensors.tilt"),
            reported.map((value) => value.toFixed(2)).join(", "),
          );
        });
    },
    [device.id, info, show, onSpeak, t],
  );

  const move = (next: Vector) => {
    setVector(next);
    send(next);
  };

  const fromPointer = (clientX: number, clientY: number): Vector => {
    const node = svg.current;
    if (!node) return vector;
    const box = node.getBoundingClientRect();
    const nx = ((clientX - box.left) / box.width - 0.5) * (PAD / (2 * PAD_R));
    // Screen y grows downward; acceleration Y grows toward the top edge.
    const ny = -(
      ((clientY - box.top) / box.height - 0.5) *
      (PAD / (2 * PAD_R))
    );
    return fromUnit(nx * 2, ny * 2, face);
  };

  const turnFace = (next: Face) => {
    if (next === face) return;
    setFace(next);
    move(fromUnit(vector[0] / G, vector[1] / G, next));
  };

  const drag = (on: boolean) => {
    draggingNow.current = on;
    setDragging(on);
  };

  const onKeyDown = (event: React.KeyboardEvent) => {
    if (disabled) return;
    const step = event.shiftKey ? 0.2 : 0.06;
    const moves: Record<string, [number, number]> = {
      ArrowLeft: [-step, 0],
      ArrowRight: [step, 0],
      ArrowUp: [0, step],
      ArrowDown: [0, -step],
    };
    const faces: Record<string, Face> = { PageUp: "up", PageDown: "down" };
    if (event.key === "Home") {
      event.preventDefault();
      move(fromUnit(0, 0, face));
      return;
    }
    if (faces[event.key]) {
      event.preventDefault();
      turnFace(faces[event.key]);
      return;
    }
    const nudge = moves[event.key];
    if (!nudge) return;
    event.preventDefault();
    move(fromUnit(vector[0] / G + nudge[0], vector[1] / G + nudge[1], face));
  };

  if (!info) return null;

  const px = PAD_MID + (vector[0] / G) * PAD_R;
  const py = PAD_MID - (vector[1] / G) * PAD_R;
  const axes =
    info.profile?.axes?.length === 3 ? info.profile.axes : ["X", "Y", "Z"];
  const unit = info.profile?.unit ?? "m/s²";

  return (
    <Figure
      caption={
        info.enabled
          ? t("deviceState.sensors.tiltHelp")
          : t("deviceState.sensors.offHelp")
      }
    >
      <svg
        ref={svg}
        viewBox={`0 0 ${PAD} ${PAD}`}
        width={148}
        height={148}
        tabIndex={disabled ? -1 : 0}
        role="group"
        aria-label={t("deviceState.sensors.tiltLabel")}
        aria-disabled={disabled}
        className={cn(
          "block shrink-0 touch-none rounded-[1.75rem] outline-none",
          disabled
            ? "opacity-(--disabled)"
            : "cursor-grab active:cursor-grabbing",
        )}
        onKeyDown={onKeyDown}
        onPointerDown={(event) => {
          if (disabled) return;
          event.preventDefault();
          (event.target as Element).setPointerCapture?.(event.pointerId);
          drag(true);
          move(fromPointer(event.clientX, event.clientY));
        }}
        onPointerMove={(event) => {
          if (disabled || !dragging) return;
          move(fromPointer(event.clientX, event.clientY));
        }}
        onPointerUp={(event) => {
          if (disabled || !dragging) return;
          drag(false);
          move(fromPointer(event.clientX, event.clientY));
        }}
        onPointerCancel={() => drag(false)}
      >
        <rect
          x={1}
          y={1}
          width={PAD - 2}
          height={PAD - 2}
          rx={26}
          fill="var(--sec-well)"
        />
        <circle
          cx={PAD_MID}
          cy={PAD_MID}
          r={PAD_R}
          fill="none"
          stroke="var(--hairline)"
          strokeWidth={1.5}
        />
        <circle
          cx={PAD_MID}
          cy={PAD_MID}
          r={PAD_R / 2}
          fill="none"
          stroke="var(--hairline)"
          strokeWidth={1}
          strokeDasharray="2 3"
        />
        {/* The datum, at the true centre of the pad. */}
        <path
          d={`M ${PAD_MID - 6} ${PAD_MID} H ${PAD_MID + 6} M ${PAD_MID} ${PAD_MID - 6} V ${PAD_MID + 6}`}
          stroke="var(--faint)"
          strokeWidth={1.5}
          strokeLinecap="round"
        />
        {/* The vector itself, centre to puck. */}
        <line
          x1={PAD_MID}
          y1={PAD_MID}
          x2={px}
          y2={py}
          stroke="var(--muted)"
          strokeWidth={1.5}
          strokeLinecap="round"
        />
        {/* Solid face up, a ring face down: the form carries the face. */}
        <circle
          cx={px}
          cy={py}
          r={7.5}
          fill={face === "down" ? "var(--panel)" : "var(--ink)"}
          stroke={face === "down" ? "var(--ink)" : "var(--panel)"}
          strokeWidth={2}
        />
      </svg>

      <Segmented<Face>
        label={t("deviceState.sensors.face")}
        value={face}
        disabled={disabled}
        onChange={turnFace}
        className="w-full"
        options={[
          { value: "up", label: t("deviceState.sensors.faceUp") },
          { value: "down", label: t("deviceState.sensors.faceDown") },
        ]}
      />

      {/* The needles follow a drag at once and settle when it ends. */}
      <div
        className="tilt-dials grid w-full grid-cols-3 justify-items-center gap-2"
        data-dragging={dragging}
      >
        {vector.map((component, index) => (
          <Dial
            key={axes[index]}
            label={axes[index]}
            unit={unit}
            value={component}
            min={-G}
            max={G}
            decimals={2}
            size={88}
          />
        ))}
      </div>
      <WriteError error={error} />
    </Figure>
  );
}
