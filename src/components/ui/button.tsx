import { Slot } from "@radix-ui/react-slot";
import { cva, type VariantProps } from "class-variance-authority";
import type * as React from "react";

import { cn } from "@/lib/utils";

/**
 * The phone world's button: a pill.
 *
 * A hover is a tonal step on the surface and a press settles the pill a few
 * percent (`.pill` in `phone.css`), the one movement a finger expects. No
 * glow, no lift, no blurred shadow. There is deliberately NO outline variant,
 * so the stock filled-plus-ghost action pair cannot be built out of these.
 *
 * The signal is never a button fill. It marks the active device, and nothing
 * else in this app is allowed to be that loud.
 */
const buttonVariants = cva(
  [
    "pill inline-flex shrink-0 cursor-pointer items-center justify-center gap-2",
    "rounded-full font-medium whitespace-nowrap outline-none select-none",
    "disabled:pointer-events-none disabled:opacity-(--disabled)",
    "aria-busy:cursor-progress",
    "[&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4",
  ].join(" "),
  {
    variants: {
      variant: {
        /** The one strong action on a surface. Ink on ground, full contrast. */
        solid: "bg-ink text-ground hover:bg-signal",
        /** The everyday action: a raised pill. */
        soft: "bg-raised text-ink hover:bg-raised-hover",
        /** Secondary, no surface until you touch it. */
        quiet: "text-muted hover:bg-raised hover:text-ink active:bg-raised",
        /**
         * Destructive. Quiet until you reach for it, then it INVERTS: ink
         * surface, ground label. There is no red in this system to warn with,
         * and nothing may outrank `--signal`, so the warning is carried by
         * being the one control in the app that flips. The states themselves
         * live on `[data-destructive]` in `globals.css`. Same treatment as
         * `IconAction danger`, so the two agree wherever they sit together.
         */
        danger: "text-muted",

        // Compatibility aliases for surfaces still on the old shadcn names.
        // They deliberately resolve to the FOUR variants above, so the stock
        // filled-plus-outlined action pair cannot be reconstructed from them.
        // Migrate to solid / soft / quiet / danger.
        default: "bg-ink text-ground hover:bg-signal",
        secondary: "bg-raised text-ink hover:bg-raised-hover",
        outline: "bg-raised text-ink hover:bg-raised-hover",
        ghost: "text-muted hover:bg-raised hover:text-ink active:bg-raised",
        link: "text-ink underline-offset-4 hover:underline",
        destructive: "text-muted",
      },
      size: {
        sm: "h-8 px-3.5 text-xs",
        md: "h-10 px-4.5 text-sm",
        lg: "h-12 px-6 text-base",
        icon: "size-10 p-0",
        /** Alias of `md`. */
        default: "h-10 px-4.5 text-sm",
      },
    },
    defaultVariants: { variant: "soft", size: "md" },
  },
);

type ButtonProps = React.ComponentProps<"button"> &
  VariantProps<typeof buttonVariants> & { asChild?: boolean };

function Button({
  className,
  variant,
  size,
  asChild = false,
  ...props
}: ButtonProps) {
  const Comp = asChild ? Slot : "button";
  return (
    <Comp
      data-slot="button"
      // The hover and press states of a destructive control are a CSS concern
      // (see `globals.css`), so the inversion holds on every surface.
      data-destructive={
        variant === "danger" || variant === "destructive" ? "" : undefined
      }
      className={cn(buttonVariants({ variant, size, className }))}
      {...props}
    />
  );
}

export { Button, buttonVariants };
