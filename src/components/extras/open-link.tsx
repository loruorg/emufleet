"use client";

import { invoke } from "@tauri-apps/api/core";
import {
  type FormEvent,
  useEffect,
  useState,
  useSyncExternalStore,
} from "react";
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
import { Input } from "@/components/ui/input";
import { messageOf } from "@/hooks/use-fleet";
import { looksLikeLink } from "@/lib/device-link";
import { showSuccessToast } from "@/lib/toast-utils";
import type { Device } from "@/types/device";

/**
 * The Open link dialog. The device menu and the palette open it through
 * `askLink`; the one host, a status item, draws it.
 */

let asked: Device | null = null;
const listeners = new Set<() => void>();

function publish(next: Device | null) {
  asked = next;
  for (const listener of listeners) listener();
}

/** Ask for a link to open in the device. */
export function askLink(device: Device) {
  publish(device);
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function OpenLinkHost() {
  const { t } = useTranslation();
  const device = useSyncExternalStore(
    subscribe,
    () => asked,
    () => null,
  );
  const [link, setLink] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (device) {
      setError(null);
      setBusy(false);
    }
  }, [device]);

  const valid = looksLikeLink(link);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!device || !valid || busy) return;
    setBusy(true);
    setError(null);
    try {
      await invoke("open_device_link", { id: device.id, url: link.trim() });
      showSuccessToast(t("extras.link.opened", { name: device.display_name }));
      publish(null);
    } catch (failure) {
      setError(messageOf(failure));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog
      open={device !== null}
      onOpenChange={(next) => {
        if (!next) publish(null);
      }}
    >
      <DialogContent>
        <form onSubmit={submit} className="flex flex-col gap-4">
          <DialogHeader>
            <DialogTitle>
              {t("extras.link.title", { name: device?.display_name ?? "" })}
            </DialogTitle>
            <DialogDescription>{t("extras.link.body")}</DialogDescription>
          </DialogHeader>
          <Input
            autoFocus
            value={link}
            inputMode="url"
            autoComplete="off"
            autoCapitalize="off"
            spellCheck={false}
            placeholder={t("extras.link.placeholder")}
            aria-label={t("extras.link.field")}
            aria-invalid={error !== null}
            aria-describedby={error ? "open-link-error" : undefined}
            className="font-data"
            onChange={(event) => {
              setLink(event.target.value);
              setError(null);
            }}
          />
          {error ? (
            <p
              id="open-link-error"
              role="alert"
              className="text-sm text-pretty"
              style={{ color: "var(--error-ink)" }}
            >
              {error}
            </p>
          ) : null}
          <DialogFooter className="flex-col-reverse items-stretch">
            <Pill
              tone="ghost"
              size="md"
              className="h-11 w-full"
              onClick={() => publish(null)}
            >
              {t("extras.link.cancel")}
            </Pill>
            <Pill
              type="submit"
              tone="solid"
              size="lg"
              className="w-full"
              disabled={!valid || busy}
            >
              {t("extras.link.open")}
            </Pill>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
