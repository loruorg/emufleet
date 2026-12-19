"use client";

import * as SelectPrimitive from "@radix-ui/react-select";
import type * as React from "react";

import { Check, Chevron } from "@/components/icons";
import { cn } from "@/lib/utils";

/**
 * A 44px sunken trigger with tonal edges, the house chevron and check. The
 * chevron states whether the menu is open; the menu is a rounded card that
 * settles from its actual side, with 40px rows a finger can hit.
 */

function Select({
  ...props
}: React.ComponentProps<typeof SelectPrimitive.Root>) {
  return <SelectPrimitive.Root data-slot="select" {...props} />;
}

function SelectValue({
  ...props
}: React.ComponentProps<typeof SelectPrimitive.Value>) {
  return <SelectPrimitive.Value data-slot="select-value" {...props} />;
}

function SelectTrigger({
  className,
  size = "default",
  children,
  ...props
}: React.ComponentProps<typeof SelectPrimitive.Trigger> & {
  size?: "sm" | "default";
}) {
  return (
    <SelectPrimitive.Trigger
      data-slot="select-trigger"
      data-size={size}
      className={cn(
        "bg-sunken text-ink data-[placeholder]:text-muted transition-[box-shadow,background-color] duration-150",
        "flex w-full cursor-pointer items-center justify-between gap-2",
        "rounded-md px-3.5 text-base whitespace-nowrap outline-none",
        "hover:bg-hover",
        "data-[state=open]:shadow-[inset_0_0_0_1.5px_var(--muted)]",
        "data-[size=default]:h-11 data-[size=sm]:h-9 data-[size=sm]:rounded-sm data-[size=sm]:px-3 data-[size=sm]:text-sm",
        "disabled:pointer-events-none disabled:opacity-(--disabled)",
        "*:data-[slot=select-value]:line-clamp-1 *:data-[slot=select-value]:flex *:data-[slot=select-value]:items-center *:data-[slot=select-value]:gap-2",
        className,
      )}
      {...props}
    >
      {children}
      <SelectPrimitive.Icon asChild>
        <Chevron className="select-chevron text-muted size-4 shrink-0" />
      </SelectPrimitive.Icon>
    </SelectPrimitive.Trigger>
  );
}

function SelectContent({
  className,
  children,
  position = "popper",
  ...props
}: React.ComponentProps<typeof SelectPrimitive.Content>) {
  return (
    <SelectPrimitive.Portal>
      <SelectPrimitive.Content
        data-slot="select-content"
        className={cn(
          "bg-float text-ink lip cast relative z-[50000] overflow-x-hidden overflow-y-auto rounded-lg",
          "max-h-(--radix-select-content-available-height) max-w-[calc(100vw-24px)] min-w-[9rem]",
          position === "popper" && "select-settle",
          className,
        )}
        position={position}
        sideOffset={6}
        collisionPadding={12}
        {...props}
      >
        <SelectScrollUpButton />
        <SelectPrimitive.Viewport
          className={cn(
            "p-1.5",
            position === "popper" &&
              "w-full min-w-[var(--radix-select-trigger-width)] scroll-my-1",
          )}
        >
          {children}
        </SelectPrimitive.Viewport>
        <SelectScrollDownButton />
      </SelectPrimitive.Content>
    </SelectPrimitive.Portal>
  );
}

function SelectItem({
  className,
  children,
  ...props
}: React.ComponentProps<typeof SelectPrimitive.Item>) {
  return (
    <SelectPrimitive.Item
      data-slot="select-item"
      className={cn(
        "focus:bg-raised focus:text-ink data-[state=checked]:text-ink text-muted relative flex min-h-10 w-full cursor-pointer items-center gap-2",
        "rounded-sm py-2 pr-9 pl-3 text-base outline-hidden select-none",
        "data-[disabled]:pointer-events-none data-[disabled]:opacity-(--disabled)",
        className,
      )}
      {...props}
    >
      <span className="absolute right-3 flex size-4 items-center justify-center">
        <SelectPrimitive.ItemIndicator>
          <Check className="text-ink size-4" />
        </SelectPrimitive.ItemIndicator>
      </span>
      <SelectPrimitive.ItemText>{children}</SelectPrimitive.ItemText>
    </SelectPrimitive.Item>
  );
}

function SelectScrollUpButton({
  className,
  ...props
}: React.ComponentProps<typeof SelectPrimitive.ScrollUpButton>) {
  return (
    <SelectPrimitive.ScrollUpButton
      data-slot="select-scroll-up-button"
      className={cn(
        "text-muted flex cursor-default items-center justify-center py-1",
        className,
      )}
      {...props}
    >
      <Chevron className="size-3.5 rotate-180" />
    </SelectPrimitive.ScrollUpButton>
  );
}

function SelectScrollDownButton({
  className,
  ...props
}: React.ComponentProps<typeof SelectPrimitive.ScrollDownButton>) {
  return (
    <SelectPrimitive.ScrollDownButton
      data-slot="select-scroll-down-button"
      className={cn(
        "text-muted flex cursor-default items-center justify-center py-1",
        className,
      )}
      {...props}
    >
      <Chevron className="size-3.5" />
    </SelectPrimitive.ScrollDownButton>
  );
}

export { Select, SelectContent, SelectItem, SelectTrigger, SelectValue };
