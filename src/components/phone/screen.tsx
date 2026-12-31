"use client";

import {
  forwardRef,
  type ReactNode,
  useCallback,
  useEffect,
  useImperativeHandle,
  useRef,
  useState,
} from "react";
import { useTranslation } from "react-i18next";

import { Back } from "@/components/icons";
import { useLayer } from "@/components/phone/layer";
import { useShell } from "@/components/shell/shell-context";
import { cn } from "@/lib/utils";

/**
 * One screen of a stack: a 44px header, then a scroll body that opens on a
 * large title. Scrolling past the large title moves it into the header, as a
 * phone does, so the name of the place never leaves the screen.
 *
 * The tab bar floats over the bottom of every screen, so the body carries its
 * height as padding and the last row can always scroll clear of it.
 */
export interface ScreenProps {
  title: string;
  /** Under the large title: a count, a state, one short line. */
  subtitle?: ReactNode;
  /** Header controls on the right. Icon buttons, at most two. */
  actions?: ReactNode;
  /** Pinned under the header, above the scroll body: a search field, a segmented control. */
  toolbar?: ReactNode;
  /** Show the title in the header from the start, with no large title. */
  compact?: boolean;
  /** Drawn in place of the large title. It holds the `data-screen-title`. */
  hero?: ReactNode;
  children: ReactNode;
  className?: string;
}

export interface ScreenHandle {
  scrollToTop: () => void;
}

export const Screen = forwardRef<ScreenHandle, ScreenProps>(function Screen(
  {
    title,
    subtitle,
    actions,
    toolbar,
    compact = false,
    hero,
    children,
    className,
  },
  ref,
) {
  const { t } = useTranslation();
  const { pop } = useShell();
  // From the screen's own place in the stack, not the stack's length: a
  // screen under a push, or one sliding out, keeps the Back it had.
  const { depth } = useLayer();
  const body = useRef<HTMLDivElement>(null);
  const [scrolled, setScrolled] = useState(false);
  const canGoBack = depth > 0;

  useImperativeHandle(ref, () => ({
    scrollToTop: () => body.current?.scrollTo({ top: 0, behavior: "smooth" }),
  }));

  const onScroll = useCallback(() => {
    const element = body.current;
    if (!element) return;
    const large = element.querySelector<HTMLElement>("[data-screen-title]");
    // The title moves into the header when its last line has left the screen.
    const end = large ? large.offsetTop + large.offsetHeight : 0;
    setScrolled(element.scrollTop > end - 4);
  }, []);

  useEffect(() => {
    onScroll();
  }, [onScroll]);

  return (
    <section
      aria-label={title}
      data-scrolled={scrolled}
      data-compact={compact}
      className={cn("relative flex min-h-0 flex-1 flex-col", className)}
    >
      <header className="screen-head bg-ground relative z-10 grid h-11 shrink-0 grid-cols-[1fr_auto_1fr] items-center px-2">
        <div className="flex min-w-0 items-center">
          {canGoBack ? (
            <button
              type="button"
              onClick={pop}
              aria-label={t("phone.back")}
              className="pill text-ink hover:bg-raised flex h-9 items-center gap-0.5 rounded-full pr-3 pl-1.5"
            >
              <Back className="size-5" />
              <span className="text-sm">{t("phone.back")}</span>
            </button>
          ) : null}
        </div>
        <h1
          tabIndex={compact ? -1 : undefined}
          data-screen-title={compact ? "" : undefined}
          className="screen-head-title font-display max-w-[min(14rem,calc(100vw-11rem))] truncate text-center text-sm tracking-wide uppercase"
        >
          {title}
        </h1>
        <div className="flex items-center justify-end gap-1">{actions}</div>
      </header>
      {toolbar ? <div className="shrink-0 px-4 pb-2">{toolbar}</div> : null}
      <div
        ref={body}
        onScroll={onScroll}
        className="relative min-h-0 flex-1 overflow-y-auto overscroll-contain"
        style={{ paddingBottom: "calc(var(--bar-bottom) + 1.5rem)" }}
      >
        {hero}
        {compact || hero ? null : (
          <div className="px-5 pt-1 pb-4">
            <h2
              tabIndex={-1}
              data-screen-title=""
              className="font-display text-ink text-[1.875rem] leading-[2.125rem] tracking-[0.01em] uppercase"
            >
              {title}
            </h2>
            {subtitle ? (
              <div className="text-muted mt-1 text-sm">{subtitle}</div>
            ) : null}
          </div>
        )}
        {children}
      </div>
    </section>
  );
});

/* -------------------------------------------------------------------------
 * Grouped lists
 * ---------------------------------------------------------------------- */

/** A titled group of rows, the unit every settings-like screen is built from. */
export function Group({
  title,
  footer,
  children,
  className,
}: {
  title?: ReactNode;
  footer?: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  return (
    <section className={cn("px-4 pb-6", className)}>
      {title ? (
        <h3 className="text-muted px-3 pb-2 text-xs font-medium tracking-[0.06em] uppercase">
          {title}
        </h3>
      ) : null}
      <div className="inset-group">{children}</div>
      {footer ? (
        <p className="text-muted px-3 pt-2 text-xs leading-relaxed">{footer}</p>
      ) : null}
    </section>
  );
}

/**
 * One row. With `onPress` it is a button and gets a chevron; without, it is a
 * plain fact. `detail` sits right-aligned in the data face. With `checked` it
 * is a check box (a select mode): a check mark in place of the chevron.
 */
export function Row({
  icon,
  label,
  description,
  detail,
  onPress,
  checked,
  chevron = Boolean(onPress) && checked === undefined,
  disabled,
  className,
  numeric,
  children,
}: {
  className?: string;
  /** Force the data face on or off for `detail`; by default it follows the value. */
  numeric?: boolean;
  icon?: ReactNode;
  label: ReactNode;
  description?: ReactNode;
  detail?: ReactNode;
  onPress?: (event: React.MouseEvent<HTMLButtonElement>) => void;
  /** Set to make the row a check box with this state. */
  checked?: boolean;
  chevron?: boolean;
  disabled?: boolean;
  children?: ReactNode;
}) {
  const content = (
    <>
      {icon ? (
        <span className="text-ink grid size-7 shrink-0 place-items-center">
          {icon}
        </span>
      ) : null}
      <span className="min-w-0 flex-1">
        <span className="text-ink block text-base leading-5">{label}</span>
        {description ? (
          <span className="text-muted mt-0.5 block text-xs leading-4">
            {description}
          </span>
        ) : null}
      </span>
      {detail ? (
        <span
          className={cn(
            "text-muted max-w-[45%] shrink-0 truncate text-right",
            (numeric ?? looksLikeData(detail))
              ? "font-data text-xs"
              : "text-sm",
          )}
        >
          {detail}
        </span>
      ) : null}
      {children}
      {checked !== undefined ? <SelectMark on={checked} /> : null}
      {chevron ? (
        <svg
          viewBox="0 0 20 20"
          className="text-faint size-4 shrink-0"
          fill="none"
          stroke="currentColor"
          strokeWidth={1.8}
          strokeLinecap="round"
          strokeLinejoin="round"
          aria-hidden="true"
        >
          <path d="m7.5 4.5 5.5 5.5-5.5 5.5" />
        </svg>
      ) : null}
    </>
  );

  const shape = cn(
    "group-row flex min-h-12 w-full items-center gap-3 px-4 py-2.5",
    className,
  );
  if (onPress && checked !== undefined) {
    return (
      <button
        type="button"
        data-pressable
        role="checkbox"
        aria-checked={checked}
        onClick={onPress}
        disabled={disabled}
        className={cn(shape, "text-left disabled:opacity-(--disabled)")}
      >
        {content}
      </button>
    );
  }
  if (onPress) {
    return (
      <button
        type="button"
        data-pressable
        onClick={onPress}
        disabled={disabled}
        className={cn(shape, "text-left disabled:opacity-(--disabled)")}
      >
        {content}
      </button>
    );
  }
  return <div className={shape}>{content}</div>;
}

/** A selected row: a disc with a check; not selected: an empty ring. */
export function SelectMark({ on }: { on: boolean }) {
  return (
    <svg
      viewBox="0 0 20 20"
      className={cn("size-5 shrink-0", on ? "text-ink" : "text-faint")}
      aria-hidden="true"
    >
      {on ? (
        <>
          <circle cx="10" cy="10" r="8.5" fill="currentColor" />
          <path
            d="m6.2 10.2 2.6 2.6 5-5.2"
            fill="none"
            stroke="var(--panel)"
            strokeWidth="1.8"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </>
      ) : (
        <circle
          cx="10"
          cy="10"
          r="8"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.5"
        />
      )}
    </svg>
  );
}

/**
 * A detail is data, set in the data face, when it carries a figure: a serial,
 * a size, a port, a count. A plain word ("Off", "None") stays in the UI face.
 */
function looksLikeData(detail: ReactNode): boolean {
  return (
    (typeof detail === "string" || typeof detail === "number") &&
    /\d/.test(String(detail))
  );
}

/* -------------------------------------------------------------------------
 * Controls
 * ---------------------------------------------------------------------- */

type PillTone = "solid" | "soft" | "ghost";

/** The one button shape of the phone frame. Solid is the screen's main action. */
export function Pill({
  tone = "soft",
  size = "md",
  className,
  children,
  ...props
}: React.ButtonHTMLAttributes<HTMLButtonElement> & {
  tone?: PillTone;
  size?: "sm" | "md" | "lg";
}) {
  return (
    <button
      type="button"
      {...props}
      className={cn(
        "pill inline-flex items-center justify-center gap-2 rounded-full font-medium whitespace-nowrap",
        size === "sm" && "h-8 px-3.5 text-xs",
        size === "md" && "h-10 px-4.5 text-sm",
        size === "lg" && "h-12 px-6 text-base",
        tone === "solid" && "bg-ink text-ground hover:bg-signal",
        tone === "soft" && "bg-raised text-ink hover:bg-raised-hover",
        tone === "ghost" && "text-ink hover:bg-raised",
        className,
      )}
    >
      {children}
    </button>
  );
}

/** A round icon button for headers and control rows. Always carries a label. */
export function RoundButton({
  label,
  className,
  children,
  ...props
}: React.ButtonHTMLAttributes<HTMLButtonElement> & { label: string }) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      {...props}
      className={cn(
        "pill text-ink hover:bg-raised grid size-9 place-items-center rounded-full",
        className,
      )}
    >
      {children}
    </button>
  );
}

/** An on/off switch drawn as one: a track and a knob that travels. */
export function Switch({
  checked,
  onChange,
  label,
  disabled,
}: {
  checked: boolean;
  onChange: (next: boolean) => void;
  label: string;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={cn(
        "relative h-7 w-12 shrink-0 rounded-full transition-colors duration-200 disabled:opacity-(--disabled)",
        checked ? "bg-ink" : "bg-track",
      )}
    >
      <span
        aria-hidden="true"
        className="switch-knob bg-ground absolute top-0.5 left-0.5 size-6 rounded-full"
        style={{ transform: checked ? "translateX(1.25rem)" : "none" }}
      />
    </button>
  );
}
