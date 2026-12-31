"use client";

import { invoke } from "@tauri-apps/api/core";
import {
  type ReactNode,
  type RefObject,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { useTranslation } from "react-i18next";

import type { DeviceKey } from "@/components/device-strip/keys";
import type { KeyId } from "@/components/device-strip/model";
import {
  Back,
  Check,
  Forward,
  FullScreen,
  Icon,
  Pin,
  Settings,
  Stop,
} from "@/components/icons";
import { toggleControls, useControlsOn } from "@/components/keymap/store";
import {
  beginRecording,
  playOn,
  saveRecording,
} from "@/components/macros/actions";
import { formatMs, loopMs } from "@/components/macros/model";
import {
  stopMacro,
  useMacros,
  usePlay,
  useRecording,
} from "@/components/macros/store";
import { type DeviceActions, messageOf } from "@/hooks/use-fleet";
import { showErrorToast } from "@/lib/toast-utils";
import { cn } from "@/lib/utils";
import type { Device } from "@/types/device";

/** Between the menu and the edge of the window, in CSS pixels. */
const MARGIN = 8;

/**
 * What the strip has no room for, over the screen beside its More button.
 * Escape, a press outside of it, or another window closes it.
 */
export function WindowMenu({
  trigger,
  onClose,
  device,
  live,
  game,
  keys,
  folded,
  pinned,
  onPin,
  fullScreen,
  onFullScreen,
  actions,
}: {
  trigger: RefObject<HTMLButtonElement | null>;
  onClose: () => void;
  device: Device;
  /** The device runs and takes input. */
  live: boolean;
  /** There are game controls for this device. */
  game: boolean;
  keys: Record<KeyId, DeviceKey>;
  /** The keys that did not fit in the strip. */
  folded: readonly KeyId[];
  pinned: boolean;
  onPin: (pinned: boolean) => void;
  fullScreen: boolean;
  onFullScreen: (fullScreen: boolean) => void;
  actions: DeviceActions;
}) {
  const { t } = useTranslation();
  const [page, setPage] = useState<"main" | "macros">("main");
  const controlsOn = useControlsOn(device.id);
  const menu = useMenu(trigger, onClose, page);
  const status: string = device.status;
  const started =
    status === "running" || status === "booting" || status === "not_responding";

  const pick = (run: () => void) => () => {
    onClose();
    run();
  };
  const show = (edit: boolean) =>
    pick(() => {
      void invoke("show_device_controls", { id: device.id, edit }).catch(
        (error: unknown) =>
          showErrorToast(t("deviceWindow.showFailed"), messageOf(error)),
      );
    });

  return (
    <div
      ref={menu}
      role="menu"
      tabIndex={-1}
      aria-label={
        page === "macros" ? t("macros.menu.label") : t("deviceWindow.more")
      }
      data-focus-ring="none"
      className="device-window-menu cast text-ink"
    >
      {page === "macros" ? (
        <MacroItems
          device={device}
          live={live}
          onBack={() => setPage("main")}
          onClose={onClose}
        />
      ) : (
        <>
          {live
            ? folded.map((id) => {
                const { label, Icon: KeyIcon, run } = keys[id];
                return (
                  <Item
                    key={id}
                    icon={<KeyIcon className="size-5" />}
                    label={label}
                    onSelect={pick(run)}
                  />
                );
              })
            : null}
          <Item
            icon={<Pin className="size-5" />}
            label={t("deviceWindow.pin")}
            checked={pinned}
            onSelect={pick(() => onPin(!pinned))}
          />
          <Item
            icon={<FullScreen className="size-5" />}
            label={t("deviceWindow.fullScreen")}
            checked={fullScreen}
            onSelect={pick(() => onFullScreen(!fullScreen))}
          />
          {live ? (
            <Item
              icon={<Icon name="record" className="size-5" />}
              label={t("macros.menu.label")}
              opens
              onSelect={() => setPage("macros")}
            />
          ) : null}
          {live && game ? (
            <>
              <Item
                icon={<Icon name="gamepad" className="size-5" />}
                label={t("keymap.bar.label")}
                checked={controlsOn}
                onSelect={pick(() => toggleControls(device.id))}
              />
              <Item
                icon={<Settings className="size-5" />}
                label={t("keymap.bar.edit")}
                onSelect={show(true)}
              />
            </>
          ) : null}
          <Item
            icon={<Icon name="fleet" className="size-5" />}
            label={t("deviceWindow.controls")}
            onSelect={show(false)}
          />
          {started ? (
            <Item
              icon={<Stop className="size-5" />}
              label={t("deviceWindow.stop")}
              disabled={actions.busy.has(device.id)}
              destructive
              onSelect={pick(() => void actions.stop(device))}
            />
          ) : null}
        </>
      )}
    </div>
  );
}

/** Record, stop, and play a macro on this device. */
function MacroItems({
  device,
  live,
  onBack,
  onClose,
}: {
  device: Device;
  live: boolean;
  onBack: () => void;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const { macros } = useMacros();
  const recording = useRecording(device.id);
  const play = usePlay(device.id);
  const playing = play?.state === "playing";
  const pick = (run: () => void) => () => {
    onClose();
    run();
  };

  return (
    <>
      <Item
        icon={<Back className="size-5" />}
        label={t("macros.menu.label")}
        onSelect={onBack}
      />
      <Item
        icon={<Icon name={recording ? "stop" : "record"} className="size-5" />}
        label={recording ? t("macros.record.stop") : t("macros.record.start")}
        disabled={!live && !recording}
        onSelect={pick(() => {
          if (recording) void saveRecording(device.id, t);
          else void beginRecording(device.id, t);
        })}
      />
      {playing ? (
        <Item
          icon={<Stop className="size-5" />}
          label={t("macros.stopName", { name: play.macroName })}
          onSelect={pick(
            () => void stopMacro([device.id], t("macros.errors.stop")),
          )}
        />
      ) : null}
      {macros.map((macro) => (
        <Item
          key={macro.id}
          icon={<Icon name="play" className="size-5" />}
          label={macro.name}
          note={t("macros.rowFacts", {
            count: macro.steps.length,
            time: formatMs(loopMs(macro.steps)),
          })}
          detail={macro.shortcut}
          disabled={!live || playing || macro.steps.length === 0}
          onSelect={pick(() => void playOn(macro, [device.id], t))}
        />
      ))}
    </>
  );
}

function Item({
  icon,
  label,
  note,
  detail,
  checked,
  opens = false,
  disabled = false,
  destructive = false,
  onSelect,
}: {
  icon: ReactNode;
  label: string;
  note?: string;
  detail?: string | null;
  /** Set to make the row a check box with this state. */
  checked?: boolean;
  /** The row opens another page of the menu. */
  opens?: boolean;
  disabled?: boolean;
  destructive?: boolean;
  onSelect: () => void;
}) {
  return (
    <button
      type="button"
      {...(checked === undefined
        ? { role: "menuitem" }
        : { role: "menuitemcheckbox", "aria-checked": checked })}
      aria-haspopup={opens ? "menu" : undefined}
      tabIndex={-1}
      disabled={disabled}
      data-destructive={destructive ? "" : undefined}
      onClick={onSelect}
      className={cn(
        "flex min-h-10 w-full items-center gap-2.5 rounded-md px-2 py-1.5 text-left disabled:opacity-(--disabled)",
        !destructive &&
          "hover:bg-raised dark:hover:bg-raised-hover disabled:hover:bg-transparent",
      )}
    >
      <span className="grid size-6 shrink-0 place-items-center">{icon}</span>
      <span className="min-w-0 flex-1 break-words">
        {label}
        {note ? <span className="text-muted block text-xs">{note}</span> : null}
      </span>
      {detail ? (
        <span className="text-muted font-data shrink-0 text-xs">{detail}</span>
      ) : null}
      {checked ? <Check className="size-4 shrink-0" weight={2} /> : null}
      {opens ? <Forward className="text-muted size-4 shrink-0" /> : null}
    </button>
  );
}

/** The place, the focus and the keys of the menu. */
function useMenu(
  trigger: RefObject<HTMLButtonElement | null>,
  onClose: () => void,
  page: string,
) {
  const menu = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  close.current = onClose;

  // Beside the button, and inside the window at any size.
  // biome-ignore lint/correctness/useExhaustiveDependencies: another page has another height.
  useLayoutEffect(() => {
    const place = () => {
      const element = menu.current;
      const button = trigger.current?.getBoundingClientRect();
      if (!element || !button) return;
      const lowest = window.innerHeight - element.offsetHeight - MARGIN;
      const top = Math.max(
        MARGIN,
        Math.min(button.bottom - element.offsetHeight, lowest),
      );
      element.style.top = `${top}px`;
      element.style.setProperty(
        "--menu-origin",
        `${button.top + button.height / 2 - top}px`,
      );
    };
    place();
    menu.current?.focus({ preventScroll: true });
    window.addEventListener("resize", place);
    return () => window.removeEventListener("resize", place);
  }, [trigger, page]);

  useEffect(() => {
    const onPress = (event: PointerEvent) => {
      const target = event.target as Element;
      if (menu.current?.contains(target)) return;
      if (trigger.current?.contains(target)) return;
      // The press closes the menu. It is not a touch on the device too.
      if (target.closest("[data-device-frame]")) event.stopPropagation();
      close.current();
    };
    const onKey = (event: KeyboardEvent) => {
      const items = [
        ...(menu.current?.querySelectorAll<HTMLElement>(
          "[role^=menuitem]:not(:disabled)",
        ) ?? []),
      ];
      const at = items.indexOf(document.activeElement as HTMLElement);
      const go = (index: number) =>
        items[(index + items.length) % items.length]?.focus();
      if (event.key === "Escape" || event.key === "Tab") close.current();
      else if (event.key === "ArrowDown") go(at + 1);
      else if (event.key === "ArrowUp") go(at < 0 ? -1 : at - 1);
      else if (event.key === "Home") go(0);
      else if (event.key === "End") go(-1);
      else return;
      event.preventDefault();
      event.stopPropagation();
    };
    const onBlur = () => close.current();
    window.addEventListener("pointerdown", onPress, true);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("pointerdown", onPress, true);
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("blur", onBlur);
    };
  }, [trigger]);

  return menu;
}
