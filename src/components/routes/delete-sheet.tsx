"use client";

import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { Pill } from "@/components/phone/screen";
import {
  assignRoute,
  deleteRoute,
  devicesOn,
  findRoute,
  useEgress,
} from "@/components/routes/store";
import { Failed } from "@/components/settings/primitives";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { useDevices } from "@/hooks/use-devices";
import { messageOf } from "@/hooks/use-fleet";
import { showSuccessToast } from "@/lib/toast-utils";
import type { RouteEntry } from "@/types/egress";

/**
 * Delete one or more routes. A route in use cannot be deleted, and traffic
 * never falls back to direct by itself, so the sheet lists the devices that
 * use it and offers to set them direct first.
 */
export function DeleteSheet({
  ids,
  onClose,
  onDeleted,
}: {
  /** The routes to delete; `null` closes the sheet. */
  ids: string[] | null;
  onClose: () => void;
  onDeleted: () => void;
}) {
  const { t } = useTranslation();
  const devices = useDevices();
  const egress = useEgress();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const live = (ids ?? [])
    .map((id) => findRoute(egress.library, id))
    .filter((route) => route !== null);
  // The sheet keeps its last content while it slides away, after the routes
  // themselves are gone.
  const held = useRef<RouteEntry[]>([]);
  if (ids && live.length > 0) held.current = live;
  const routes = ids && live.length > 0 ? live : held.current;
  const users = routes.flatMap((route) =>
    devicesOn(egress.library, route.id).map((deviceId) => ({
      deviceId,
      route,
      name:
        devices.find((device) => device.id === deviceId)?.display_name ??
        deviceId,
    })),
  );
  const single = routes.length === 1 ? routes[0] : null;

  const run = async () => {
    setBusy(true);
    setError(null);
    try {
      for (const user of users) await assignRoute(user.deviceId, null);
      for (const route of routes) await deleteRoute(route.id);
      showSuccessToast(
        single
          ? t("routes.delete.doneOne", { name: single.name })
          : t("routes.delete.doneMany", { count: routes.length }),
      );
      onDeleted();
    } catch (failure) {
      setError(messageOf(failure));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog
      open={ids !== null}
      onOpenChange={(next) => {
        if (!next && !busy) {
          setError(null);
          onClose();
        }
      }}
    >
      <DialogContent>
        <DialogHeader>
          <DialogTitle>
            {single
              ? t("routes.delete.titleOne", { name: single.name })
              : t("routes.delete.titleMany", { count: routes.length })}
          </DialogTitle>
          <DialogDescription>
            {users.length > 0
              ? t(single ? "routes.delete.inUse" : "routes.delete.inUseMany", {
                  count: users.length,
                })
              : t("routes.delete.body")}
          </DialogDescription>
        </DialogHeader>

        {users.length > 0 ? (
          <ul className="inset-group max-h-56 overflow-y-auto">
            {users.map((user) => (
              <li
                key={`${user.route.id}-${user.deviceId}`}
                className="group-row flex min-h-12 items-center gap-3 px-4 py-2"
              >
                <span className="text-ink min-w-0 flex-1 truncate text-base">
                  {user.name}
                </span>
                {single ? null : (
                  <span className="text-muted max-w-[45%] truncate text-xs">
                    {user.route.name}
                  </span>
                )}
              </li>
            ))}
          </ul>
        ) : null}

        {error ? (
          <Failed title={t("routes.delete.failed")} detail={error} />
        ) : null}

        <DialogFooter className="flex-col-reverse items-stretch">
          <Pill
            tone="ghost"
            className="h-11 w-full"
            disabled={busy}
            onClick={onClose}
          >
            {t("routes.common.cancel")}
          </Pill>
          <Pill
            tone="solid"
            size="lg"
            className="w-full"
            disabled={busy || routes.length === 0}
            aria-busy={busy || undefined}
            onClick={() => void run()}
          >
            {users.length > 0
              ? t("routes.delete.directAndDelete", { count: users.length })
              : t("routes.delete.confirm")}
          </Pill>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
