"use client";

import * as DialogPrimitive from "@radix-ui/react-dialog";
import type { TFunction } from "i18next";
import type { ReactElement } from "react";
import { useEffect, useState } from "react";

import { Shot } from "@/components/inspector/ops/parts";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { readCapture } from "@/hooks/use-ops";
import type { Screenshot } from "@/types/capture";

const captureKeys = new WeakMap<Screenshot, number>();
let nextCaptureKey = 0;

/** Capture stamps have second precision; object identity also survives bursts. */
export function screenshotKey(shot: Screenshot): number {
  const existing = captureKeys.get(shot);
  if (existing !== undefined) return existing;
  const key = ++nextCaptureKey;
  captureKeys.set(shot, key);
  return key;
}

/**
 * The real capture, fitted whole. The full picture is read from disk when the
 * preview opens, and the thumbnail shows until it arrives. Radix returns focus
 * to the exact control that opened it.
 */
export function ScreenshotPreview({
  path,
  thumbnail,
  ratio,
  title,
  description,
  children,
  t,
}: {
  /** The saved file. `null` when the capture was not saved. */
  path: string | null;
  thumbnail: string | null;
  ratio: number;
  /** The device's name. */
  title: string;
  description: string;
  children: ReactElement;
  t: TFunction;
}) {
  const [open, setOpen] = useState(false);
  const [full, setFull] = useState<string | null>(null);

  useEffect(() => {
    if (!open || !path) return;
    let current = true;
    readCapture(path)
      .then((source) => {
        if (current) setFull(source);
      })
      .catch(() => {
        // The thumbnail, or the fallback text, stays on screen.
      });
    return () => {
      current = false;
    };
  }, [open, path]);

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        setOpen(next);
        if (!next) setFull(null);
      }}
    >
      <DialogPrimitive.Trigger asChild>{children}</DialogPrimitive.Trigger>
      <DialogContent className="gap-3">
        <DialogHeader>
          <DialogTitle className="break-words">
            {t("operationsMotion.screenshot.title", { name: title })}
          </DialogTitle>
          <DialogDescription className="font-data text-xs">
            {description}
          </DialogDescription>
        </DialogHeader>
        <div
          className="relative mx-auto min-h-0 max-w-full overflow-hidden rounded-[1.25rem] bg-black"
          style={{
            aspectRatio: ratio,
            height: `min(calc(100dvh - 15rem), calc((100vw - 2.5rem) / ${ratio}), 42rem)`,
          }}
        >
          <Shot
            source={full ?? thumbnail}
            fit="contain"
            alt={description}
            fallback={t("operationsMotion.screenshot.unavailable")}
          />
        </div>
      </DialogContent>
    </Dialog>
  );
}
