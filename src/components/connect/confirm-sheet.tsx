"use client";

import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";

import { Pill } from "@/components/phone/screen";
import { Failed } from "@/components/settings/primitives";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";

/**
 * Ask before an action that changes files or breaks clients: what it does,
 * then Cancel and the action. `children` shows what will change.
 */
export function ConfirmSheet({
  open,
  title,
  body,
  action,
  busy = false,
  error = null,
  children,
  onConfirm,
  onClose,
}: {
  open: boolean;
  title: string;
  body: string;
  /** The label of the button that does it. */
  action: string;
  busy?: boolean;
  error?: string | null;
  children?: ReactNode;
  onConfirm: () => void;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next && !busy) onClose();
      }}
    >
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription>{body}</DialogDescription>
        </DialogHeader>
        {children}
        {error ? (
          <Failed title={t("connect.confirm.failed")} detail={error} />
        ) : null}
        <DialogFooter className="flex-col-reverse items-stretch">
          <Pill
            tone="ghost"
            className="h-11 w-full"
            disabled={busy}
            onClick={onClose}
          >
            {t("connect.confirm.cancel")}
          </Pill>
          <Pill
            tone="solid"
            size="lg"
            className="w-full"
            disabled={busy}
            aria-busy={busy || undefined}
            onClick={onConfirm}
          >
            {action}
          </Pill>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
