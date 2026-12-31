"use client";

import * as DialogPrimitive from "@radix-ui/react-dialog";
import {
  AnimatePresence,
  type HTMLMotionProps,
  motion,
  type PanInfo,
  useDragControls,
} from "motion/react";
import type * as React from "react";
import {
  createContext,
  useCallback,
  useContext,
  useRef,
  useSyncExternalStore,
} from "react";
import { useTranslation } from "react-i18next";

import { Close } from "@/components/icons";
import {
  MAX_REVEAL_BLUR,
  useMotionScale,
  useTransitionFor,
} from "@/lib/motion";
import { cn } from "@/lib/utils";

/**
 * A bottom sheet in a phone-sized window, a centred card in a wide one.
 *
 * Narrow (under 640px), the sheet rises from the bottom edge on a CSS keyframe
 * whose resting state is the plain style, so a stalled frame loop still shows
 * the finished sheet. It carries a grabber: drag it down past a third of the
 * way, or flick it, to dismiss. Escape, the close mark and the scrim dismiss
 * it too. A sheet that must not close (`nonDismissable`) has no drag.
 *
 * Wide, it arrives from a state that is already fully READABLE: a small
 * vertical offset plus a blur capped at MAX_REVEAL_BLUR. The overlay is the
 * only thing here that touches opacity, it holds no content, and it rests at a
 * visible scrim so a stalled sheet still has a backdrop.
 */

const DialogOpenContext = createContext(false);

/** The control outside of every dialog that led to the open one. */
let origin: Element | null = null;

/**
 * Give the focus back when a dialog has left. A dialog that opened from a row
 * of another one goes back to the control that opened the first. While a new
 * dialog holds the focus, it keeps it.
 */
function restoreFocus(event: Event, opener: Element | null) {
  event.preventDefault();
  const now = document.activeElement;
  if (now && now !== document.body && now.isConnected) return;
  const target = opener?.isConnected ? opener : origin;
  if (target instanceof HTMLElement && !target.closest("[inert]")) {
    target.focus({ preventScroll: true });
  }
}

const NARROW = "(max-width: 639px)";

function subscribeNarrow(listener: () => void): () => void {
  const query = window.matchMedia(NARROW);
  query.addEventListener("change", listener);
  return () => query.removeEventListener("change", listener);
}

function useNarrow(): boolean {
  return useSyncExternalStore(
    subscribeNarrow,
    () => window.matchMedia(NARROW).matches,
    () => true,
  );
}

/** How far down a released sheet must be, or how fast, before it closes. */
const DISMISS_PX = 120;
const DISMISS_VELOCITY = 600;

function Dialog({
  ...props
}: React.ComponentProps<typeof DialogPrimitive.Root>) {
  return (
    <DialogOpenContext.Provider value={props.open ?? false}>
      <DialogPrimitive.Root data-slot="dialog" {...props} />
    </DialogOpenContext.Provider>
  );
}

function DialogPortal({
  ...props
}: React.ComponentProps<typeof DialogPrimitive.Portal>) {
  return <DialogPrimitive.Portal data-slot="dialog-portal" {...props} />;
}

type DialogContentProps = Omit<
  React.ComponentProps<typeof DialogPrimitive.Content>,
  "forceMount" | "asChild"
> &
  HTMLMotionProps<"div"> & {
    hideClose?: boolean;
    nonDismissable?: boolean;
  };

function DialogContent({
  className,
  children,
  hideClose,
  nonDismissable,
  transition,
  style,
  ...props
}: DialogContentProps) {
  const open = useContext(DialogOpenContext);
  const { t } = useTranslation();
  const sheet = useTransitionFor("state");
  const travel = useTransitionFor("layout");
  const scale = useMotionScale();
  const narrow = useNarrow();
  const drag = useDragControls();
  const closeRef = useRef<HTMLButtonElement>(null);
  const opener = useRef<Element | null>(null);
  const wasOpen = useRef(false);
  if (open && !wasOpen.current && typeof document !== "undefined") {
    opener.current = document.activeElement;
    if (!opener.current?.closest("[data-slot=dialog-content]")) {
      origin = opener.current;
    }
  }
  wasOpen.current = open;
  const draggable = narrow && !nonDismissable;

  const onDragEnd = useCallback((_: unknown, info: PanInfo) => {
    if (info.offset.y > DISMISS_PX || info.velocity.y > DISMISS_VELOCITY) {
      closeRef.current?.click();
    }
  }, []);

  return (
    <DialogPortal forceMount>
      <AnimatePresence>
        {open ? (
          <DialogPrimitive.Overlay asChild forceMount key="overlay">
            <motion.div
              data-slot="dialog-overlay"
              initial={{ opacity: 0.55 }}
              animate={{ opacity: 1 }}
              exit={{ opacity: 0 }}
              transition={sheet}
              className="fixed inset-0 z-9999"
              style={{ background: "var(--overlay)" }}
            />
          </DialogPrimitive.Overlay>
        ) : null}

        {open ? (
          <DialogPrimitive.Content
            key="content"
            asChild
            forceMount
            onCloseAutoFocus={(event) => restoreFocus(event, opener.current)}
            onEscapeKeyDown={
              nonDismissable ? (event) => event.preventDefault() : undefined
            }
            onInteractOutside={
              nonDismissable ? (event) => event.preventDefault() : undefined
            }
          >
            <motion.div
              data-slot="dialog-content"
              data-sheet={narrow ? "" : undefined}
              drag={draggable ? "y" : false}
              dragControls={drag}
              dragListener={false}
              dragConstraints={{ top: 0, bottom: 0 }}
              dragElastic={{ top: 0.04, bottom: 0.9 }}
              onDragEnd={draggable ? onDragEnd : undefined}
              // Narrow: the rise is a CSS keyframe (see `primitives.css`), so
              // Motion only owns the drag and the exit. Wide: travel carries
              // the entrance and the blur is capped so a sheet whose animation
              // never ticks is still READABLE.
              initial={
                narrow
                  ? false
                  : {
                      y: scale ? 10 : 0,
                      filter: scale
                        ? `blur(${MAX_REVEAL_BLUR}px)`
                        : "blur(0px)",
                    }
              }
              animate={narrow ? { y: 0 } : { y: 0, filter: "blur(0px)" }}
              exit={
                narrow
                  ? { y: scale ? "100%" : 0 }
                  : { y: scale ? 6 : 0, filter: "blur(0px)" }
              }
              transition={transition ?? (narrow ? travel : sheet)}
              className={cn(
                "bg-float lip cast fixed z-10000 flex flex-col gap-4 outline-none",
                narrow
                  ? "sheet-rise inset-x-0 bottom-0 max-h-[calc(100dvh-var(--bar-top)-8px)] rounded-t-xl px-5 pt-7 pb-[max(1.5rem,env(safe-area-inset-bottom))]"
                  : "top-1/2 left-1/2 max-h-[82dvh] w-[min(520px,calc(100vw-96px))] -translate-x-1/2 -translate-y-1/2 rounded-xl p-6",
                className,
                // A call site may size its dialog for a wide window. In a
                // phone-sized one the sheet owns its geometry, so these come
                // last and win the merge.
                narrow &&
                  "inset-x-0 top-auto bottom-0 w-auto max-w-none translate-x-0 translate-y-0 overflow-y-auto overscroll-contain rounded-t-xl rounded-b-none",
              )}
              {...props}
              style={
                narrow
                  ? { ...style, width: undefined, maxWidth: undefined }
                  : style
              }
            >
              {narrow ? (
                <div
                  aria-hidden="true"
                  data-grabber=""
                  onPointerDown={(event) => {
                    if (draggable) drag.start(event);
                  }}
                  className={cn(
                    "absolute inset-x-0 top-0 flex h-7 items-start justify-center pt-2",
                    draggable ? "cursor-grab touch-none" : "",
                  )}
                >
                  <span className="bg-track block h-[5px] w-9 rounded-full" />
                </div>
              ) : null}
              {children}
              {!hideClose ? (
                <DialogPrimitive.Close
                  ref={closeRef}
                  className={cn(
                    "pill text-muted hover:bg-raised hover:text-ink absolute grid size-9 cursor-pointer place-items-center rounded-full outline-none",
                    narrow ? "top-4 right-3" : "top-4 right-4",
                  )}
                >
                  <Close className="size-4" />
                  <span className="sr-only">{t("common.buttons.close")}</span>
                </DialogPrimitive.Close>
              ) : (
                // The drag still needs a way to ask Radix to close.
                <DialogPrimitive.Close
                  ref={closeRef}
                  tabIndex={-1}
                  aria-hidden="true"
                  className="sr-only"
                />
              )}
            </motion.div>
          </DialogPrimitive.Content>
        ) : null}
      </AnimatePresence>
    </DialogPortal>
  );
}

function DialogHeader({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="dialog-header"
      className={cn(
        "flex shrink-0 flex-col gap-1.5 pr-10 text-left",
        className,
      )}
      {...props}
    />
  );
}

/** The actions row. It wraps rather than clip when a sheet is narrow. */
function DialogFooter({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="dialog-footer"
      className={cn(
        "flex shrink-0 flex-wrap items-center gap-2 pt-1",
        className,
      )}
      {...props}
    />
  );
}

function DialogTitle({
  className,
  ...props
}: React.ComponentProps<typeof DialogPrimitive.Title>) {
  return (
    <DialogPrimitive.Title
      data-slot="dialog-title"
      className={cn(
        "text-ink text-lg leading-tight font-semibold wrap-anywhere text-balance",
        className,
      )}
      {...props}
    />
  );
}

function DialogDescription({
  className,
  ...props
}: React.ComponentProps<typeof DialogPrimitive.Description>) {
  return (
    <DialogPrimitive.Description
      data-slot="dialog-description"
      className={cn("text-muted text-sm text-pretty", className)}
      {...props}
    />
  );
}

export {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
};
