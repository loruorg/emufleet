"use client";

import { revealItemInDir } from "@tauri-apps/plugin-opener";
import type { TFunction } from "i18next";
import { useEffect, useId, useRef, useState } from "react";

import { Camera, Record as RecordMark, Stop } from "@/components/icons";
import {
  Actions,
  Body,
  Caption,
  Field,
  Figure,
  Meter,
  Segmented,
  TextInput,
} from "@/components/inspector/kit";
import { Shot } from "@/components/inspector/ops/parts";
import {
  ScreenshotPreview,
  screenshotKey,
} from "@/components/inspector/ops/screenshot-preview";
import { PendingMark } from "@/components/motion/pending-mark";
import { Pill } from "@/components/phone/screen";
import { Failure, Note } from "@/components/ui/states";
import {
  announce,
  captureStampMs,
  openContactSheet,
  type RecordingChoice,
  retryCapture,
  startRecording,
  stopRecording,
  takeFleetScreenshot,
  takeScreenshot,
  useDeviceHistory,
  useDeviceRecording,
  useDeviceShots,
  useLastRecording,
  useOps,
  useSecondTicker,
} from "@/hooks/use-ops";
import { formatBytes, formatClock, formatElapsed } from "@/lib/format";
import { cn } from "@/lib/utils";
import type {
  CaptureEntry,
  Recording,
  RecordingEngine,
  Screenshot,
} from "@/types/capture";
import type { Device } from "@/types/device";

/**
 * Screenshots and screen recording.
 *
 * The newest screenshot drops into a frame at the top, with its size and time
 * under it. A recording shows the clock that runs and one way to stop it, and
 * a finished one shows its files. Every saved capture of this device, also
 * from earlier sessions, is listed with a way to reveal it on disk.
 */

/** A phone's proportions, for a frame with no picture in it yet. */
const PHONE_RATIO = 1080 / 2400;

export function CaptureSummary({
  device,
  t,
}: {
  device: Device;
  t: TFunction;
}) {
  const recording = useDeviceRecording(device.id);
  const history = useDeviceHistory(device.id);
  const now = useSecondTicker(recording !== null);
  const started = captureStampMs(recording?.startedAt);

  if (recording) {
    return (
      <span className="text-ink">
        {t("ops.capture.recording", {
          time: formatElapsed(started ? now - started : 0),
        })}
      </span>
    );
  }
  if (history.length === 0) return <span>{t("ops.common.none")}</span>;
  return (
    <span key={history.length} className="tick-in inline-block">
      {t("ops.capture.saved", { count: history.length })}
    </span>
  );
}

export function CaptureBody({ device, t }: { device: Device; t: TFunction }) {
  const busy = useOps((ops) => ops.busy);
  const captureError = useOps((ops) => ops.captureError);
  const fleetSet = useOps((ops) => ops.fleetSet);
  const shots = useDeviceShots(device.id);
  const history = useDeviceHistory(device.id);
  const recording = useDeviceRecording(device.id);
  const last = useLastRecording(device.id);
  const seen = useRef({ deviceId: device.id, shots: new Set(shots) });
  useEffect(() => {
    seen.current = { deviceId: device.id, shots: new Set(shots) };
  }, [device.id, shots]);

  const running = device.status === "running";
  const shooting = busy[`shot:${device.id}`] === true;
  const fleetShooting = busy["shot.fleet"] === true;
  const starting = busy[`rec:${device.id}`] === true;
  const stopping = recording
    ? busy[`rec.stop:${recording.id}`] === true ||
      recording.state === "finishing"
    : false;
  const failure = captureError[device.id] ?? null;
  const fleetFailure = captureError.fleet ?? null;
  const latest = shots[0] ?? null;
  const fresh =
    latest !== null &&
    seen.current.deviceId === device.id &&
    !seen.current.shots.has(latest);

  return (
    <Body>
      <span role="status" aria-live="polite" className="sr-only">
        {starting
          ? t("operationsMotion.recording.starting")
          : stopping
            ? t("operationsMotion.recording.stopping")
            : null}
      </span>

      <Figure
        caption={
          latest ? (
            <span className="font-data">{facts(latest, t)}</span>
          ) : running ? null : (
            t("ops.capture.needsRunning")
          )
        }
      >
        <HeroFrame shot={latest} fresh={fresh} t={t} />
      </Figure>

      <Actions fill>
        <Pill
          tone="solid"
          size="lg"
          disabled={!running || shooting}
          onClick={async () => {
            const shot = await takeScreenshot(device.id);
            if (shot) announce(t("ops.live.shotTaken"));
          }}
        >
          <Camera className="size-5" />
          {shooting ? t("ops.capture.working") : t("ops.capture.screenshot")}
        </Pill>
      </Actions>

      {recording ? (
        <LiveRecording
          recording={recording}
          stopping={stopping}
          onStop={async () => {
            const done = await stopRecording(recording.id);
            if (done?.state === "finished") {
              announce(
                t("ops.live.recordingStopped", { count: done.files.length }),
              );
            }
          }}
          t={t}
        />
      ) : (
        <RecordControls
          running={running}
          starting={starting}
          onStart={async (choice) => {
            const started = await startRecording(device.id, choice);
            if (started && started.state !== "failed")
              announce(t("ops.live.recordingStarted"));
          }}
          t={t}
        />
      )}

      {failure ? (
        <Failure
          title={t("ops.capture.errorTitle")}
          detail={failure.message}
          action={t("ops.common.retry")}
          onAction={() => void retryCapture(device.id)}
        />
      ) : null}

      {last && !recording ? <RecordingResult recording={last} t={t} /> : null}

      {history.length > 0 ? (
        <div className="flex flex-col gap-1">
          <Caption aside={String(history.length)}>
            {t("ops.capture.savedTitle")}
          </Caption>
          <ul className="flex flex-col">
            {history.map((entry) => (
              <HistoryRow key={entryKey(entry)} entry={entry} t={t} />
            ))}
          </ul>
        </div>
      ) : null}

      <div className="flex flex-col gap-2">
        <Caption>{t("ops.capture.fleetTitle")}</Caption>
        {fleetSet ? (
          <Note className="px-1">
            {t("ops.capture.fleetSubtitle", {
              shots: fleetSet.shots.length,
              attempted: fleetSet.attempted,
              time: stampClock(fleetSet.capturedAt),
            })}
          </Note>
        ) : null}
        <Actions fill>
          <Pill
            tone="soft"
            size="md"
            className="h-11"
            disabled={fleetShooting}
            onClick={async () => {
              const set = await takeFleetScreenshot();
              if (set) {
                announce(
                  t("ops.live.fleetShot", {
                    count: set.shots.length,
                    attempted: set.attempted,
                  }),
                );
              }
            }}
          >
            {fleetShooting
              ? t("ops.capture.working")
              : t("ops.capture.fleetShot")}
          </Pill>
        </Actions>
        {fleetSet ? (
          <Actions fill>
            <Pill
              tone="ghost"
              size="md"
              className="h-11"
              onClick={openContactSheet}
            >
              {t("ops.capture.showLast")}
            </Pill>
          </Actions>
        ) : null}
        {fleetFailure ? (
          <Failure
            title={t("ops.capture.errorTitle")}
            detail={fleetFailure.message}
            action={t("ops.common.retry")}
            onAction={() => void retryCapture("fleet")}
          />
        ) : null}
      </div>
    </Body>
  );
}

/* -------------------------------------------------------------------------
 * The frame
 * ---------------------------------------------------------------------- */

/** The newest capture in a phone-shaped frame, or the empty frame. */
function HeroFrame({
  shot,
  fresh,
  t,
}: {
  shot: Screenshot | null;
  fresh: boolean;
  t: TFunction;
}) {
  const ratio =
    shot?.width && shot.height ? shot.width / shot.height : PHONE_RATIO;
  // Landscape captures sit wider and shorter, inside the same footprint.
  const width = ratio >= 1 ? "min(100%, 15rem)" : "8.5rem";

  return (
    <div
      className="relative overflow-hidden rounded-[1.25rem]"
      style={{ width, aspectRatio: `${ratio}` }}
    >
      {shot ? (
        <ScreenshotPreview
          path={shot.path}
          thumbnail={shot.thumbnailUrl}
          ratio={ratio}
          title={shot.deviceLabel}
          description={describe(shot, t)}
          t={t}
        >
          <button
            key={screenshotKey(shot)}
            type="button"
            title={describe(shot, t)}
            aria-label={t("operationsMotion.screenshot.open", {
              description: describe(shot, t),
            })}
            className={cn(
              "relative block size-full cursor-pointer bg-black outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)]",
              fresh && "ops-shot-in",
            )}
          >
            <Shot
              source={shot.thumbnailUrl}
              alt={describe(shot, t)}
              fallback={t("ops.capture.noPreview")}
            />
          </button>
        </ScreenshotPreview>
      ) : (
        <span className="bg-sunken text-muted flex size-full items-center justify-center px-4 text-center text-xs">
          {t("ops.capture.empty")}
        </span>
      )}
    </div>
  );
}

/* -------------------------------------------------------------------------
 * Recording
 * ---------------------------------------------------------------------- */

/** How to record, chosen before Record. */
function RecordControls({
  running,
  starting,
  onStart,
  t,
}: {
  running: boolean;
  starting: boolean;
  onStart: (choice: RecordingChoice) => void | Promise<void>;
  t: TFunction;
}) {
  const ceiling = useOps(
    (ops) => ops.settings?.recordingLimits.maxTotalSeconds ?? 14400,
  );
  const [engine, setEngine] = useState<RecordingEngine>("adb");
  const [seconds, setSeconds] = useState("");
  const fieldId = useId();

  const typed = seconds.trim();
  const parsed = typed === "" ? null : Number(typed);
  const invalid =
    parsed !== null &&
    (!Number.isInteger(parsed) || parsed < 1 || parsed > ceiling);

  return (
    <div className="flex flex-col gap-3">
      <Segmented<RecordingEngine>
        label={t("ops.capture.engineLabel")}
        value={engine}
        onChange={setEngine}
        options={[
          { value: "adb", label: t("ops.capture.engineVideo") },
          { value: "console", label: t("ops.capture.engineSound") },
        ]}
      />
      <Field
        label={t("ops.capture.lengthLabel")}
        htmlFor={fieldId}
        error={invalid ? t("ops.capture.lengthRule", { max: ceiling }) : null}
      >
        <TextInput
          id={fieldId}
          inputMode="numeric"
          value={seconds}
          onChange={(event) => setSeconds(event.target.value)}
          placeholder={t("ops.capture.lengthPlaceholder")}
          aria-invalid={invalid || undefined}
          autoComplete="off"
        />
      </Field>
      <Actions fill>
        <Pill
          tone="soft"
          size="md"
          disabled={!running || starting || invalid}
          aria-busy={starting}
          className="h-11"
          onClick={() => void onStart({ engine, durationSeconds: parsed })}
        >
          {starting ? (
            <PendingMark className="size-4" />
          ) : (
            <RecordMark className="size-[18px]" />
          )}
          {starting
            ? t("operationsMotion.recording.starting")
            : t("ops.capture.record")}
        </Pill>
      </Actions>
    </div>
  );
}

function LiveRecording({
  recording,
  stopping,
  onStop,
  t,
}: {
  recording: Recording;
  stopping: boolean;
  onStop: () => void | Promise<void>;
  t: TFunction;
}) {
  const now = useSecondTicker(true);
  const started = captureStampMs(recording.startedAt);
  const elapsed = started ? Math.max(0, now - started) : 0;
  const planned = recording.plan.repeat
    ? null
    : recording.plan.segments.reduce((total, seconds) => total + seconds, 0);
  const progress = planned ? Math.min(1, elapsed / 1000 / planned) : null;

  return (
    <div className="flex flex-col gap-2">
      <div className="flex items-baseline justify-between gap-3 px-1">
        <span className="text-ink text-base font-medium">
          {t(`ops.capture.recState.${recording.state}`)}
        </span>
        <span className="font-data text-ink text-xl" data-numeric>
          {formatElapsed(elapsed)}
        </span>
      </div>
      <Meter
        value={progress}
        label={t(`ops.capture.recState.${recording.state}`)}
      />
      <span className="font-data text-muted px-1 text-xs">
        {t(
          recording.engine === "console"
            ? "ops.capture.engineSound"
            : "ops.capture.engineVideo",
        )}
        {planned ? ` · ${formatElapsed(planned * 1000)}` : null}
      </span>
      <Actions fill>
        <Pill
          tone="ghost"
          size="md"
          data-destructive=""
          disabled={stopping}
          aria-busy={stopping}
          className="h-11"
          onClick={() => void onStop()}
        >
          {stopping ? (
            <PendingMark className="size-4" />
          ) : (
            <Stop className="size-[18px]" />
          )}
          {stopping
            ? t("operationsMotion.recording.stopping")
            : t("ops.capture.stopRecord")}
        </Pill>
      </Actions>
    </div>
  );
}

/** What the last recording of this device left on disk. */
function RecordingResult({
  recording,
  t,
}: {
  recording: Recording;
  t: TFunction;
}) {
  const first = recording.files[0]?.path ?? null;
  if (!first) return null;
  const bytes = recording.files.reduce((total, file) => total + file.bytes, 0);
  return (
    <div className="flex flex-col gap-2">
      <div className="flex flex-col gap-0.5 px-1">
        <span className="text-ink text-base font-medium">
          {t(`ops.capture.recState.${recording.state}`)}
        </span>
        <span className="font-data text-muted text-xs">
          {t("ops.capture.files", { count: recording.files.length })} ·{" "}
          {formatBytes(bytes)}
        </span>
        <span title={first} className="font-data text-muted text-xs break-all">
          {first}
        </span>
      </div>
      <Actions fill>
        <Pill
          tone="soft"
          size="md"
          className="h-11"
          onClick={() => void revealItemInDir(first)}
        >
          {t("ops.capture.reveal")}
        </Pill>
      </Actions>
    </div>
  );
}

/* -------------------------------------------------------------------------
 * Saved captures
 * ---------------------------------------------------------------------- */

function entryKey(entry: CaptureEntry): string {
  return entry.kind === "screenshot" ? entry.path : (entry.files[0] ?? "");
}

function HistoryRow({ entry, t }: { entry: CaptureEntry; t: TFunction }) {
  const path = entryKey(entry);
  const label =
    entry.kind === "screenshot"
      ? t("ops.capture.kindShot")
      : t("ops.capture.kindRecording", { count: entry.files.length });
  const stamp =
    entry.kind === "screenshot" ? entry.capturedAt : entry.startedAt;
  const meta = [stampClock(stamp), formatBytes(entry.bytes)].join(" · ");

  const text = (
    <span className="flex min-w-0 flex-1 flex-col text-left">
      <span className="text-ink text-sm">{label}</span>
      <span className="font-data text-muted truncate text-xs">{meta}</span>
    </span>
  );

  return (
    <li className="flex min-h-12 items-center gap-2 px-1">
      {entry.kind === "screenshot" ? (
        <ScreenshotPreview
          path={entry.path}
          thumbnail={null}
          ratio={
            entry.width && entry.height
              ? entry.width / entry.height
              : PHONE_RATIO
          }
          title={entry.deviceLabel}
          description={meta}
          t={t}
        >
          <button
            type="button"
            title={path}
            aria-label={t("operationsMotion.screenshot.open", {
              description: meta,
            })}
            className="ops-choose flex min-w-0 flex-1 rounded-xl py-1.5 outline-none"
          >
            {text}
          </button>
        </ScreenshotPreview>
      ) : (
        <span title={path} className="flex min-w-0 flex-1 py-1.5">
          {text}
        </span>
      )}
      <Pill
        tone="ghost"
        size="sm"
        className="shrink-0"
        onClick={() => void revealItemInDir(path)}
      >
        {t("ops.capture.reveal")}
      </Pill>
    </li>
  );
}

/* -------------------------------------------------------------------------
 * Text
 * ---------------------------------------------------------------------- */

/** `1280×2856 · 412 KB · 14:22:07`, the facts a capture carries. */
function facts(shot: Screenshot, t: TFunction): string {
  return [
    shot.width && shot.height
      ? t("ops.capture.dimensions", { width: shot.width, height: shot.height })
      : null,
    formatBytes(shot.bytes),
    stampClock(shot.capturedAt),
  ]
    .filter(Boolean)
    .join(" · ");
}

/** The facts, led by the device's name: the spoken label of a capture. */
function describe(shot: Screenshot, t: TFunction): string {
  return `${shot.deviceLabel} · ${facts(shot, t)}`;
}

/** `14:22:07` from a capture stamp, whichever shape the backend sent. */
export function stampClock(stamp: string | null | undefined): string {
  return formatClock(captureStampMs(stamp));
}
