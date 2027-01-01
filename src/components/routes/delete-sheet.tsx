"use client";

import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { Pill } from "@/components/phone/screen";
import { deleteRoute, findRoute, useEgress } from "@/components/routes/store";
import { Failed } from "@/components/settings/primitives";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { messageOf } from "@/lib/message";
import { showSuccessToast } from "@/lib/toast-utils";
import type { RouteEntry } from "@/types/egress";

/**
 * Delete one or more routes. A route in use cannot be deleted: traffic never
 * goes around a route by itself. Then the sheet says who uses it.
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
  const single = routes.length === 1 ? routes[0] : null;

  const run = async () => {
    setBusy(true);
    setError(null);
    try {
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
          <DialogDescription>{t("routes.delete.body")}</DialogDescription>
        </DialogHeader>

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
            {t("routes.delete.confirm")}
          </Pill>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
