"use client";

import { type FormEvent, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

import { useExtraMenuRows } from "@/components/extras/menu-rows";
import { Icon, type IconName, type IconProps } from "@/components/icons";
import { Mark } from "@/components/icons/mark";
import { openEditor } from "@/components/keymap/store";
import { Pill, RoundButton, Row, Switch } from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import type { DeviceActions } from "@/hooks/use-fleet";
import { requestWipe } from "@/hooks/use-ops";
import { setAppSetting, useAppSettings } from "@/hooks/use-settings";
import { openDeviceWindow } from "@/lib/windows";
import type { Device } from "@/types/device";

/**
 * The device menu in the screen header: Open in window, Restart, Rename,
 * Wipe, Delete, and the screen size. Each one that cannot run now says why.
 */

/** The longest name the backend stores (`commands/rename.rs`). */
const MAX_NAME_CHARS = 100;

type Sheet = "menu" | "rename" | "delete" | null;

function More(props: IconProps) {
  return (
    <Mark {...props}>
      <path d="M4.5 10h.01M10 10h.01M15.5 10h.01" strokeWidth={2.6} />
    </Mark>
  );
}

export function DeviceMenu({
  device,
  actions,
}: {
  device: Device;
  actions: DeviceActions;
}) {
  const { t } = useTranslation();
  const [sheet, setSheet] = useState<Sheet>(null);
  const status: string = device.status;
  const busy = actions.busy.has(device.id);
  const running = status === "running";
  const stopped = status === "stopped" || status === "error";
  const extras = useExtraMenuRows(device, () => setSheet(null));

  return (
    <>
      <RoundButton
        label={t("phone.menu.label")}
        aria-haspopup="dialog"
        onClick={() => setSheet("menu")}
      >
        <More className="size-5" />
      </RoundButton>

      <MenuSheet
        open={sheet === "menu"}
        onClose={() => setSheet(null)}
        device={device}
        rows={[
          {
            key: "window",
            icon: "window",
            label: stopped ? t("windows.startDevice") : t("windows.openDevice"),
            reason: null,
            run: () => {
              setSheet(null);
              void openDeviceWindow(device.id, stopped);
            },
          },
          ...extras,
          {
            key: "game",
            icon: "gamepad",
            label: t("keymap.menu.edit"),
            reason: running ? null : t("phone.menu.needsRunning"),
            run: () => {
              setSheet(null);
              openEditor(device.id);
            },
          },
          {
            key: "restart",
            icon: "restart",
            label: t("phone.menu.restart"),
            reason: running ? null : t("phone.menu.needsRunning"),
            run: () => {
              setSheet(null);
              void actions.restart(device);
            },
          },
          {
            key: "rename",
            icon: "settings",
            label: t("phone.menu.rename"),
            reason: null,
            run: () => setSheet("rename"),
          },
          {
            key: "wipe",
            icon: "disk",
            label: t("phone.menu.wipe"),
            reason: null,
            run: () => {
              setSheet(null);
              requestWipe(device);
            },
          },
          {
            key: "delete",
            icon: "trash",
            label: t("phone.menu.delete"),
            reason: stopped ? null : t("phone.menu.needsStopped"),
            run: () => setSheet("delete"),
          },
        ]}
        busy={busy}
      />

      <RenameSheet
        open={sheet === "rename"}
        device={device}
        busy={busy}
        onClose={() => setSheet(null)}
        onRename={async (name) => {
          if (await actions.rename(device, name)) setSheet(null);
        }}
      />

      <DeleteSheet
        open={sheet === "delete"}
        device={device}
        busy={busy}
        onClose={() => setSheet(null)}
        onDelete={() => actions.remove(device)}
      />
    </>
  );
}

interface MenuRow {
  key: string;
  icon: IconName;
  label: string;
  /** Why the row cannot run now, or `null` when it can. */
  reason: string | null;
  run: () => void;
}

function MenuSheet({
  open,
  onClose,
  device,
  rows,
  busy,
}: {
  open: boolean;
  onClose: () => void;
  device: Device;
  rows: MenuRow[];
  busy: boolean;
}) {
  const { t } = useTranslation();
  const settings = useAppSettings();
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{device.display_name}</DialogTitle>
          <DialogDescription className="sr-only">
            {t("phone.menu.label")}
          </DialogDescription>
        </DialogHeader>
        <div className="-mx-4 flex flex-col">
          {rows.map((row) => (
            <Row
              key={row.key}
              icon={<Icon name={row.icon} className="size-5" />}
              label={row.label}
              description={row.reason ?? undefined}
              chevron={false}
              disabled={busy || row.reason !== null}
              onPress={row.run}
            />
          ))}
          <Row
            label={t("phone.menu.fullHeight")}
            description={t("phone.menu.fullHeightNote")}
          >
            <Switch
              checked={settings.deviceFullHeight}
              onChange={(next) => setAppSetting("deviceFullHeight", next)}
              label={t("phone.menu.fullHeight")}
            />
          </Row>
        </div>
      </DialogContent>
    </Dialog>
  );
}

function RenameSheet({
  open,
  device,
  busy,
  onClose,
  onRename,
}: {
  open: boolean;
  device: Device;
  busy: boolean;
  onClose: () => void;
  onRename: (name: string) => Promise<void>;
}) {
  const { t } = useTranslation();
  const [name, setName] = useState(device.display_name);
  useEffect(() => {
    if (open) setName(device.display_name);
  }, [open, device.display_name]);

  const trimmed = name.trim();
  const valid =
    trimmed.length > 0 &&
    trimmed.length <= MAX_NAME_CHARS &&
    trimmed !== device.display_name;

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (valid && !busy) void onRename(trimmed);
  };

  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()}>
      <DialogContent>
        <form onSubmit={submit} className="flex flex-col gap-4">
          <DialogHeader>
            <DialogTitle>{t("phone.menu.renameTitle")}</DialogTitle>
            <DialogDescription>{t("phone.menu.renameBody")}</DialogDescription>
          </DialogHeader>
          <Input
            autoFocus
            value={name}
            maxLength={MAX_NAME_CHARS}
            aria-label={t("phone.menu.renameField")}
            onChange={(event) => setName(event.target.value)}
          />
          <DialogFooter className="flex-col-reverse items-stretch">
            <Pill
              tone="ghost"
              size="md"
              className="h-11 w-full"
              onClick={onClose}
            >
              {t("phone.menu.cancel")}
            </Pill>
            <Pill
              type="submit"
              tone="solid"
              size="lg"
              className="w-full"
              disabled={!valid || busy}
            >
              {t("phone.menu.renameConfirm")}
            </Pill>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function DeleteSheet({
  open,
  device,
  busy,
  onClose,
  onDelete,
}: {
  open: boolean;
  device: Device;
  busy: boolean;
  onClose: () => void;
  onDelete: () => Promise<boolean>;
}) {
  const { t } = useTranslation();
  const { popToRoot } = useShell();
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>
            {t("phone.menu.deleteTitle", { name: device.display_name })}
          </DialogTitle>
          <DialogDescription>{t("phone.menu.deleteBody")}</DialogDescription>
        </DialogHeader>
        <DialogFooter className="flex-col-reverse items-stretch">
          <Pill
            tone="ghost"
            size="md"
            className="h-11 w-full"
            onClick={onClose}
          >
            {t("phone.menu.cancel")}
          </Pill>
          <Pill
            tone="soft"
            size="lg"
            data-destructive=""
            className="w-full"
            disabled={busy}
            onClick={async () => {
              if (await onDelete()) {
                onClose();
                popToRoot();
              }
            }}
          >
            {t("phone.menu.deleteConfirm")}
          </Pill>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
