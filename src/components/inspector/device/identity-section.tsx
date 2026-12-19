"use client";

import type { TFunction } from "i18next";
import { useEffect, useMemo, useState } from "react";

import { barrierScore } from "@/components/fleet-strip/barriers";
import { LongFact } from "@/components/inspector/device/controls";
import { Body, Fact, Rows } from "@/components/inspector/kit";
import { Row } from "@/components/phone/screen";
import { useBootReport } from "@/hooks/use-devices";
import {
  elapsedSince,
  ellipsizeMiddle,
  formatDate,
  formatElapsed,
  formatImageLine,
  serialFor,
} from "@/lib/format";
import type { Device } from "@/types/device";

/**
 * Identity: the strings a developer retypes all day.
 *
 * The device screen already carries the display name, the state and the
 * serial, so this section holds the full set as rows a thumb can copy from:
 * the AVD name the `emulator -avd` command needs, the serial adb wants, the
 * image, the instance key, the boot policy, and the two flags that change what
 * a start will do.
 */

export function IdentitySummary({
  device,
  t,
}: {
  device: Device;
  t: TFunction;
}) {
  const event = useBootReport(device.id);
  const passed = barrierScore(event, device.status);

  // The one live region for a device's state. Status moved from stopped to
  // booting to running with nothing announcing it; this says it out loud, and
  // costs no layout because it is only ever read.
  const spoken =
    device.status === "booting"
      ? `${device.display_name}: ${t("common.status.booting")}. ${t(
          "deviceInspector.identity.barriers",
          { passed },
        )}`
      : `${device.display_name}: ${t(`common.status.${device.status}`)}`;

  return (
    <>
      <span title={device.avd_name}>
        {ellipsizeMiddle(device.avd_name, 14)}
      </span>
      <span role="status" aria-live="polite" className="sr-only">
        {spoken}
      </span>
    </>
  );
}

export function IdentityBody({ device, t }: { device: Device; t: TFunction }) {
  const elapsed = useTicker(
    device.status === "booting" ? device.boot_started_at : null,
  );

  const flags = [
    device.read_only ? t("deviceInspector.identity.readOnly") : null,
    device.pending_wipe ? t("deviceInspector.identity.pendingWipe") : null,
  ].filter((value): value is string => value !== null);

  const policy = device.boot_policy;
  const policyLabel =
    policy.mode === "namedSnapshot"
      ? t("deviceInspector.identity.policy.namedSnapshot", {
          name: policy.name,
        })
      : t(`deviceInspector.identity.policy.${policy.mode}`);

  const serial = serialFor(device.port);
  const image = formatImageLine(device.api_level, device.tag, device.abi);

  return (
    <Body>
      <Rows label={t("deviceInspector.identity.title")}>
        <LongFact
          label={t("deviceInspector.identity.avdName")}
          value={device.avd_name}
          copy={device.avd_name}
        />
        <Fact
          label={t("deviceInspector.identity.serial")}
          value={serial}
          copy={serial}
        />
        {device.status === "booting" && elapsed !== null ? (
          <Fact
            label={t("common.status.booting")}
            value={formatElapsed(elapsed)}
          />
        ) : null}
        <LongFact label={t("deviceInspector.identity.image")} value={image} />
        <LongFact
          label={t("deviceInspector.identity.preset")}
          value={device.preset_id}
        />
        <Row label={t("deviceInspector.identity.bootPolicy")}>
          <span className="text-muted max-w-[60%] text-right text-sm break-words">
            {policyLabel}
          </span>
        </Row>
        <Row
          label={t("deviceInspector.identity.flags")}
          description={
            flags.length > 0
              ? flags.join(" · ")
              : t("deviceInspector.identity.none")
          }
        />
        <LongFact
          label={t("deviceInspector.identity.instance")}
          value={device.instance_id}
          copy={device.instance_id}
          muted
        />
        <Fact
          label={t("deviceInspector.identity.created")}
          value={formatDate(device.created_at)}
          muted
        />
      </Rows>
    </Body>
  );
}

/** A one-second tick that only runs while something is actually elapsing. */
function useTicker(startedAt: string | null): number | null {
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
