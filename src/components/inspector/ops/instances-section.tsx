"use client";

import type { TFunction } from "i18next";
import { useEffect, useState } from "react";

import { Plus, Stop } from "@/components/icons";
import { Actions, Body, Caption } from "@/components/inspector/kit";
import { Node, Spine, SpineItem } from "@/components/inspector/ops/parts";
import { Pill, RoundButton } from "@/components/phone/screen";
import { Failure, Note, Waiting } from "@/components/ui/states";
import {
  announce,
  loadFanOutPreflight,
  startFanOut,
  stopAllInstances,
  stopInstance,
  useDeviceInstances,
  useOps,
} from "@/hooks/use-ops";
import { NO_VALUE } from "@/lib/format";
import type { Device } from "@/types/device";
import type { InstancePlan, InstanceRecord } from "@/types/fleet";

/**
 * Multi-instance fan-out: N read-only copies of one AVD, copy-on-write.
 *
 * The thing worth seeing is the relationship — which instance is the writable
 * original and which are siblings sharing its disk. So the list is drawn as a
 * lineage on one spine: the AVD at the top, every instance that is up hung
 * below it as a node, and the instances the current count WOULD start drawn
 * as dashed nodes on a dashed spine. The plan is visible before it is run.
 */

const MAX_INSTANCES = 32;
const NONE: string[] = [];

export function InstancesSummary({
  device,
  t,
}: {
  device: Device;
  t: TFunction;
}) {
  const instances = useDeviceInstances(device.id);
  const instancesLoaded = useOps((ops) => ops.instancesLoaded);

  if (!instancesLoaded) return <span>{NO_VALUE}</span>;
  if (instances.length === 0) return <span>{t("ops.common.none")}</span>;
  return (
    <span key={instances.length} className="tick-in inline-block">
      {t("ops.instances.summary", { count: instances.length })}
    </span>
  );
}

export function InstancesBody({ device, t }: { device: Device; t: TFunction }) {
  const instances = useDeviceInstances(device.id);
  const instancesLoaded = useOps((ops) => ops.instancesLoaded);
  const listError = useOps((ops) => ops.instancesError);
  const deviceError = useOps((ops) => ops.instanceErrors[device.id] ?? null);
  const preflight = useOps((ops) => ops.fanOutPreflight[device.id] ?? null);
  const failures = useOps((ops) => ops.fanOutFailures[device.id] ?? NONE);
  const busy = useOps((ops) => ops.busy);
  const [count, setCount] = useState(1);
  const instancesError = deviceError ?? listError;
  const starting = busy[`fanout:${device.id}`] === true;
  const stoppingAll = busy[`instances.all:${device.id}`] === true;

  // The plan is re-read whenever the count changes and again once a launch has
  // settled, so the dashed nodes always describe what THIS press would do.
  useEffect(() => {
    if (!starting) void loadFanOutPreflight(device.id, count);
  }, [device.id, count, starting]);

  if (!instancesLoaded && !preflight) {
    return (
      <Body>
        <Waiting>{t("ops.instances.loading")}</Waiting>
      </Body>
    );
  }

  if (instancesError && instances.length === 0 && !preflight) {
    return (
      <Body>
        <Failure
          title={t("ops.instances.errorTitle")}
          detail={instancesError}
          action={t("ops.common.retry")}
          onAction={() => void loadFanOutPreflight(device.id, count)}
        />
      </Body>
    );
  }

  const planned = (preflight?.planned ?? []).filter(
    (plan) =>
      !instances.some((row) => row.instanceId === plan.instanceId) &&
      !(plan.role === "primary" && device.status !== "stopped"),
  );
  const ceiling = Math.max(
    1,
    Math.min(MAX_INSTANCES, preflight?.freePorts ?? MAX_INSTANCES),
  );

  return (
    <Body>
      <p className="text-muted px-1 text-sm text-pretty">
        {t("ops.instances.lead")}
      </p>

      <Spine label={t("ops.instances.title")}>
        <SpineItem index={0} node={<Node form="disc" large />}>
          <div className="flex min-h-14 min-w-0 flex-1 flex-col justify-center py-2 pr-2">
            <span
              title={device.display_name}
              className="text-ink truncate text-base leading-5"
            >
              {device.display_name}
            </span>
            <span
              title={device.avd_name}
              className="font-data text-muted mt-0.5 truncate text-xs"
            >
              {device.avd_name}
            </span>
          </div>
        </SpineItem>

        {instances.map((instance, index) => (
          <InstanceItem
            key={instance.instanceId}
            index={index + 1}
            deviceId={device.id}
            instance={instance}
            t={t}
            busy={busy[`instance:${instance.instanceId}`] === true}
          />
        ))}

        {planned.map((plan, index) => (
          <PlannedItem
            key={plan.instanceId}
            index={instances.length + index + 1}
            plan={plan}
            t={t}
          />
        ))}
      </Spine>

      {instances.length === 0 && planned.length === 0 ? (
        <Note className="px-1">{t("ops.instances.empty")}</Note>
      ) : null}

      <div className="flex flex-col gap-3">
        <Caption
          aside={
            preflight
              ? t("ops.instances.freePorts", { count: preflight.freePorts })
              : undefined
          }
        >
          {t("ops.instances.count")}
        </Caption>
        <div
          role="group"
          aria-label={t("ops.instances.count")}
          className="flex items-center justify-between gap-3"
        >
          <RoundButton
            label={t("ops.instances.fewer")}
            disabled={count <= 1 || starting}
            onClick={() => setCount((value) => Math.max(1, value - 1))}
            className="bg-raised size-11 shrink-0 disabled:opacity-(--disabled)"
          >
            <svg
              viewBox="0 0 20 20"
              className="size-5"
              fill="none"
              stroke="currentColor"
              strokeWidth={1.5}
              strokeLinecap="round"
              aria-hidden="true"
            >
              <path d="M5 10h10" />
            </svg>
          </RoundButton>
          <span
            key={count}
            aria-live="polite"
            className="tick-in font-data text-ink text-[2rem] leading-none"
          >
            {count}
          </span>
          <RoundButton
            label={t("ops.instances.more")}
            disabled={count >= ceiling || starting}
            onClick={() => setCount((value) => Math.min(ceiling, value + 1))}
            className="bg-raised size-11 shrink-0 disabled:opacity-(--disabled)"
          >
            <Plus className="size-5" />
          </RoundButton>
        </div>

        <Actions fill>
          <Pill
            tone="solid"
            size="lg"
            disabled={starting || (preflight ? !preflight.canStart : false)}
            onClick={async () => {
              const report = await startFanOut(
                device.id,
                count,
                preflight?.needsUnlockConfirmation ?? false,
              );
              if (report) {
                announce(
                  t("ops.live.instancesStarted", {
                    count: report.started.length,
                  }),
                );
              }
            }}
          >
            {starting
              ? t("ops.instances.starting")
              : preflight?.needsUnlockConfirmation
                ? t("ops.instances.forceStart")
                : t("ops.instances.start", { count })}
          </Pill>
        </Actions>

        {instances.length > 0 ? (
          <Actions fill>
            <Pill
              tone="ghost"
              size="md"
              data-destructive=""
              className="h-11"
              disabled={stoppingAll}
              onClick={async () => {
                const ok = await stopAllInstances(device.id);
                if (ok) announce(t("ops.live.instanceStopped"));
              }}
            >
              {stoppingAll
                ? t("ops.instances.stopping")
                : t("ops.instances.stopAll")}
            </Pill>
          </Actions>
        ) : null}
      </div>

      {preflight?.needsUnlockConfirmation ||
      (preflight && !preflight.canStart && preflight.blockedReason) ||
      failures.length > 0 ||
      instancesError ? (
        <div className="flex flex-col gap-1.5 px-1">
          {preflight?.needsUnlockConfirmation ? (
            <Note tone="ink">
              {t("ops.instances.locksTitle")}{" "}
              {preflight.locks.state === "unproven"
                ? preflight.locks.reason
                : ""}
            </Note>
          ) : preflight && !preflight.canStart && preflight.blockedReason ? (
            <Note tone="error">{preflight.blockedReason}</Note>
          ) : null}

          {failures.length > 0 ? (
            <>
              <Note tone="error">
                {t("ops.instances.failures", { count: failures.length })}
              </Note>
              {failures.map((failure) => (
                <Note key={failure}>{failure}</Note>
              ))}
            </>
          ) : null}

          {instancesError ? <Note tone="error">{instancesError}</Note> : null}
        </div>
      ) : null}
    </Body>
  );
}

/* -------------------------------------------------------------------------
 * The lineage
 * ---------------------------------------------------------------------- */

function InstanceItem({
  deviceId,
  instance,
  index,
  t,
  busy,
}: {
  deviceId: string;
  instance: InstanceRecord;
  index: number;
  t: TFunction;
  busy: boolean;
}) {
  const primary = instance.role === "primary";
  return (
    <SpineItem index={index} node={<Node form={primary ? "disc" : "ring"} />}>
      <div className="flex min-h-14 min-w-0 flex-1 flex-col justify-center py-2 pr-2">
        <span
          title={`${instance.serial} · adb ${instance.adbPort}`}
          className="font-data text-ink truncate text-sm"
        >
          {instance.serial}
        </span>
        <span className="text-muted mt-0.5 truncate text-xs">
          {primary ? t("ops.instances.primary") : t("ops.instances.readOnly")}
        </span>
      </div>
      <RoundButton
        label={t("ops.instances.stop", { name: instance.serial })}
        data-destructive=""
        disabled={busy}
        onClick={async () => {
          const ok = await stopInstance(deviceId, instance.instanceId);
          if (ok) announce(t("ops.live.instanceStopped"));
        }}
        className="text-muted size-11 shrink-0 disabled:opacity-(--disabled)"
      >
        <Stop className="size-5" />
      </RoundButton>
    </SpineItem>
  );
}

function PlannedItem({
  plan,
  index,
  t,
}: {
  plan: InstancePlan;
  index: number;
  t: TFunction;
}) {
  return (
    <SpineItem index={index} planned node={<Node form="dashed" />}>
      <div className="flex min-h-14 min-w-0 flex-1 flex-col justify-center py-2 pr-2">
        <span
          title={plan.instanceId}
          className="font-data text-muted truncate text-sm"
        >
          {plan.instanceId}
        </span>
        <span className="text-faint mt-0.5 truncate text-xs">
          {t("ops.instances.planned")} ·{" "}
          {plan.snapshotSupport === "disabledByReadOnly"
            ? t("ops.instances.readOnly")
            : t("ops.instances.primary")}
        </span>
      </div>
    </SpineItem>
  );
}
