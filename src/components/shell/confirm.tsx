"use client";

import { useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";

import { Pill } from "@/components/phone/screen";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";

/**
 * One confirmation sheet for the whole app, for actions that cannot be undone
 * and that a palette command or a row can start. `askConfirm` resolves `true`
 * only when the user presses the action; Cancel, Escape and the scrim give
 * `false`.
 */

export interface ConfirmRequest {
  title: string;
  body: string;
  /** The label of the button that does it: a verb, never "OK". */
  action: string;
  /** True for an action that removes or resets something. */
  destructive?: boolean;
}

interface Pending extends ConfirmRequest {
  resolve: (confirmed: boolean) => void;
}

let pending: Pending | null = null;
const listeners = new Set<() => void>();

function publish(next: Pending | null) {
  pending = next;
  for (const listener of listeners) listener();
}

export function askConfirm(request: ConfirmRequest): Promise<boolean> {
  // A second request answers the first one "no": only one sheet shows.
  pending?.resolve(false);
  return new Promise((resolve) => publish({ ...request, resolve }));
}

function answer(confirmed: boolean) {
  const current = pending;
  publish(null);
  current?.resolve(confirmed);
}

const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => listeners.delete(listener);
};
const snapshot = () => pending;

/** Mount one time, in the shell. */
export function ConfirmHost() {
  const { t } = useTranslation();
  const request = useSyncExternalStore(subscribe, snapshot, () => null);
  return (
    <Dialog
      open={request !== null}
      onOpenChange={(open) => !open && answer(false)}
    >
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{request?.title}</DialogTitle>
          <DialogDescription>{request?.body}</DialogDescription>
        </DialogHeader>
        <DialogFooter className="flex-col-reverse items-stretch">
          <Pill
            tone="ghost"
            size="md"
            className="h-11 w-full"
            onClick={() => answer(false)}
          >
            {t("common.buttons.cancel")}
          </Pill>
          <Pill
            tone={request?.destructive ? "soft" : "solid"}
            size="lg"
            data-destructive={request?.destructive ? "" : undefined}
            className="w-full"
            onClick={() => answer(true)}
          >
            {request?.action}
          </Pill>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
