"use client";

import { useTranslation } from "react-i18next";

import type { DeviceKey } from "@/components/device-strip/keys";
import type { KeyId } from "@/components/device-strip/model";
import { RoundButton } from "@/components/phone/screen";
import { cn } from "@/lib/utils";

/**
 * The keys of a device in one strip: a column beside the screen in a device
 * window, a row under it on the device page.
 */
export function DeviceStrip({
  axis,
  keys,
  groups,
  disabled = false,
  start,
  end,
  className,
}: {
  axis: "x" | "y";
  /** What the keys do. Not needed without keys. */
  keys?: Record<KeyId, DeviceKey>;
  /** The keys to show, in groups. */
  groups: readonly (readonly KeyId[])[];
  disabled?: boolean;
  /** Buttons before the keys, as one group. */
  start?: React.ReactNode;
  /** Buttons after the keys, as one group. */
  end?: React.ReactNode;
  className?: string;
}) {
  const { t } = useTranslation();
  return (
    <div
      role="toolbar"
      aria-label={t("phone.keys.label")}
      aria-orientation={axis === "x" ? "horizontal" : "vertical"}
      data-axis={axis}
      className={cn("device-strip bg-panel", className)}
    >
      {start ? <div className="device-strip-group">{start}</div> : null}
      {groups.map((group) => (
        <div key={group[0]} className="device-strip-group">
          {group.map((id) => {
            const key = keys?.[id];
            if (!key) return null;
            const { label, Icon, run } = key;
            return (
              <StripButton
                key={id}
                label={label}
                disabled={disabled}
                onClick={run}
              >
                <Icon className="size-5" />
              </StripButton>
            );
          })}
        </div>
      ))}
      {end ? <div className="device-strip-group">{end}</div> : null}
    </div>
  );
}

/** A round button of a strip. It takes the pointer only where it is drawn. */
export function StripButton({
  small = false,
  className,
  ...props
}: React.ComponentProps<typeof RoundButton> & { small?: boolean }) {
  return (
    <RoundButton
      {...props}
      className={cn("shrink-0 after:inset-0", small && "size-7", className)}
    />
  );
}
