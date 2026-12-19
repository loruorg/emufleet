"use client";

/**
 * Rotation and folding, as the device reports them.
 *
 * The rotation is where the device faces, from its `orientation` sensor. The
 * screen is the guest's choice and can stay behind: with auto-rotate off, or
 * with an app that keeps one orientation. The backend reads both, so this
 * shows the device's state and says when the screen did not turn. Turning on
 * auto-rotate is offered, never done for the user.
 *
 * The posture comes from the hinge sensors, read back after each change.
 */

import { invoke } from "@tauri-apps/api/core";
import type { TFunction } from "i18next";
import { type CSSProperties, useEffect } from "react";
import { Icon } from "@/components/icons";
import { Actions, RowPicker, Rows } from "@/components/inspector/kit";
import { Note } from "@/components/inspector/state/shared";
import { Pill, Row } from "@/components/phone/screen";
import {
  postureChannel,
  rotationChannel,
  usePosture,
  useRotation,
  useWriter,
} from "@/hooks/use-device-state";
import { NO_VALUE } from "@/lib/format";
import type { Device } from "@/types/device";
import type {
  DeviceSensors,
  Posture,
  PostureState,
  Rotation,
  RotationState,
  Screen,
} from "@/types/sensors";

const ROTATIONS: Rotation[] = [
  "portrait",
  "landscape",
  "reversePortrait",
  "reverseLandscape",
];

/** The hinge glyph's angle when the device reports none: open flat. */
const OPEN = 180;

export function Physical({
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
  const foldable = sensors.folding?.foldable ?? false;
  const rotation = useRotation(device);
  const posture = usePosture(device, foldable);
  const writer = useWriter();

  // Read again each time the panel opens: a turn from the device screen keys
  // does not report here.
  useEffect(() => {
    if (reachable) void rotationChannel.refresh(device.id);
  }, [device.id, reachable]);
  useEffect(() => {
    if (reachable && foldable) void postureChannel.refresh(device.id);
  }, [device.id, reachable, foldable]);

  const disabled = !reachable || writer.busy;
  const state = rotation.value;
  const current = state?.rotation ?? null;
  const rotationName = (value: Rotation) =>
    t(`deviceState.sensors.rotationValue.${value}`);

  const turn = async (call: () => Promise<RotationState>) => {
    const next = await writer.run(rotationChannel, device.id, call);
    if (next) onSpeak(t("deviceState.sensors.rotation"), spoken(next, t));
  };

  const fold = async (next: Posture) => {
    const read = await writer.run(postureChannel, device.id, () =>
      invoke<PostureState>("set_posture", {
        deviceId: device.id,
        posture: next,
      }),
    );
    if (read) {
      onSpeak(
        t("deviceState.sensors.posture"),
        read.posture
          ? t(`deviceState.sensors.postureValue.${read.posture}`)
          : t("deviceState.common.unknown"),
      );
    }
  };

  const hinges = posture.value?.hinges ?? [];
  const shownPosture = posture.value?.posture ?? null;
  const angle = hinges[0]?.degrees ?? OPEN;
  const screen = state?.screen ?? null;

  return (
    <>
      <Rows>
        <Row
          icon={
            <svg
              viewBox="0 0 28 28"
              width={28}
              height={28}
              aria-hidden="true"
              focusable="false"
            >
              {/* A screen, portrait, with the top edge marked. The whole
                  glyph turns, so the quarter it moved is what you read. */}
              <g
                className="rot-glyph"
                style={
                  {
                    "--turn": `${current ? ROTATIONS.indexOf(current) * 90 : 0}deg`,
                  } as CSSProperties
                }
              >
                <rect
                  x={8.5}
                  y={3}
                  width={11}
                  height={22}
                  rx={2.5}
                  fill="none"
                  stroke="currentColor"
                  strokeWidth={1.5}
                />
                <path
                  d="M12 6.5h4"
                  stroke="currentColor"
                  strokeWidth={1.5}
                  strokeLinecap="round"
                />
              </g>
            </svg>
          }
          label={t("deviceState.sensors.rotation")}
          description={
            screen?.kind === "held" ? heldText(t, screen).stays : undefined
          }
        >
          <RowPicker<Rotation | "">
            label={t("deviceState.sensors.rotation")}
            value={current ?? ""}
            disabled={disabled}
            options={[
              ...(current
                ? []
                : [{ value: "" as const, label: NO_VALUE, disabled: true }]),
              ...ROTATIONS.map((option) => ({
                value: option,
                label: rotationName(option),
              })),
            ]}
            onChange={(option) => {
              if (!option) return;
              void turn(() =>
                invoke<RotationState>("set_orientation", {
                  deviceId: device.id,
                  rotation: option,
                }),
              );
            }}
          />
        </Row>
        <Row
          icon={<Icon name="rotate" className="size-5" />}
          label={t("deviceState.sensors.rotate")}
          disabled={disabled}
          chevron={false}
          onPress={() =>
            void turn(() =>
              invoke<RotationState>("rotate_device", { deviceId: device.id }),
            )
          }
        />
        {foldable ? (
          <Row
            icon={
              <svg
                viewBox="0 0 28 28"
                width={28}
                height={28}
                role="img"
                aria-label={t("deviceState.sensors.hingeLabel", {
                  value: shownPosture
                    ? t(`deviceState.sensors.postureValue.${shownPosture}`)
                    : t("deviceState.common.unknown"),
                })}
              >
                {/* Two leaves on one hinge. The right leaf turns to the
                    angle the hinge sensor reports. */}
                <rect
                  x={3}
                  y={3}
                  width={9}
                  height={12}
                  rx={2}
                  fill="none"
                  stroke="currentColor"
                  strokeWidth={1.5}
                />
                <rect
                  x={2}
                  y={-12}
                  width={9}
                  height={12}
                  rx={2}
                  fill="none"
                  stroke="currentColor"
                  strokeWidth={1.5}
                  className="hinge-leaf"
                  style={{ "--open": `${180 - angle}deg` } as CSSProperties}
                />
                <circle cx={14} cy={15} r={1.75} fill="currentColor" />
              </svg>
            }
            label={t("deviceState.sensors.posture")}
            description={
              hinges.length > 0
                ? t("deviceState.sensors.hingeAngle", {
                    value: hinges
                      .map((hinge) =>
                        t("deviceState.sensors.degrees", {
                          value: Math.round(hinge.degrees),
                        }),
                      )
                      .join(", "),
                  })
                : undefined
            }
          >
            <RowPicker<Posture | "">
              label={t("deviceState.sensors.posture")}
              value={shownPosture ?? ""}
              disabled={disabled}
              options={[
                ...(shownPosture
                  ? []
                  : [{ value: "" as const, label: NO_VALUE, disabled: true }]),
                ...(sensors.folding?.postures ?? []).map((option) => ({
                  value: option.posture,
                  label: t(
                    `deviceState.sensors.postureValue.${option.posture}`,
                  ),
                })),
              ]}
              onChange={(next) => {
                if (next) void fold(next);
              }}
            />
          </Row>
        ) : (
          <Row
            icon={<Icon name="fold" className="text-faint size-5" />}
            label={t("deviceState.sensors.posture")}
            description={t("deviceState.sensors.notFoldable")}
          />
        )}
      </Rows>
      <ScreenNote
        screen={screen}
        disabled={disabled}
        t={t}
        onAutoRotate={() =>
          void turn(() =>
            invoke<RotationState>("enable_auto_rotate", {
              deviceId: device.id,
            }),
          )
        }
      />
      {writer.error ? <Note tone="error">{writer.error}</Note> : null}
      {!writer.error && rotation.phase === "error" && rotation.error ? (
        <Note tone="error">{rotation.error}</Note>
      ) : null}
      {!writer.error && posture.phase === "error" && posture.error ? (
        <Note tone="error">{posture.error}</Note>
      ) : null}
    </>
  );
}

/** Why the screen did not turn, and the fix when there is one. */
function ScreenNote({
  screen,
  disabled,
  onAutoRotate,
  t,
}: {
  screen: Screen | null;
  disabled: boolean;
  onAutoRotate: () => void;
  t: TFunction;
}) {
  if (screen?.kind === "unread") {
    return (
      <Note>
        {t("deviceState.sensors.screenUnread", { message: screen.message })}
      </Note>
    );
  }
  if (screen?.kind !== "held") return null;
  const why = <Note>{heldText(t, screen).why}</Note>;
  if (screen.reason === "locked") return why;
  return (
    <>
      {why}
      <Actions>
        <Pill className="h-11" disabled={disabled} onClick={onAutoRotate}>
          {t("deviceState.sensors.autoRotateOn")}
        </Pill>
      </Actions>
    </>
  );
}

/**
 * What a held screen shows, and why it stayed. Shared with the palette,
 * which says the same in a toast.
 */
export function heldText(
  t: TFunction,
  screen: Extract<Screen, { kind: "held" }>,
): { stays: string; why: string } {
  return {
    stays: t("deviceState.sensors.screenHeld", {
      rotation: t(`deviceState.sensors.rotationValue.${screen.shows}`),
    }),
    why:
      screen.reason === "autoRotateOff"
        ? t("deviceState.sensors.holdAutoRotateOff")
        : t("deviceState.sensors.holdLocked"),
  };
}

/** The sentence a screen reader hears after a turn. */
function spoken(state: RotationState, t: TFunction): string {
  const facing = t(`deviceState.sensors.rotationValue.${state.rotation}`);
  if (state.screen?.kind !== "held") return facing;
  return `${facing}. ${heldText(t, state.screen).stays}`;
}
