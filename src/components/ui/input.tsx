import type * as React from "react";

import { cn } from "@/lib/utils";

/**
 * A sunken field, 44px tall: a finger-sized target in the phone world. The edge
 * comes from tone (a step down from the surface), not from a drawn box. Focus
 * draws an inner edge; the keyboard ring from `globals.css` still shows on top.
 */
function Input({ className, type, ...props }: React.ComponentProps<"input">) {
  return (
    <input
      type={type}
      data-slot="input"
      className={cn(
        "bg-sunken text-ink placeholder:text-muted h-11 w-full min-w-0",
        "rounded-md px-3.5 text-base outline-none",
        "transition-[background-color,box-shadow] duration-150 ease-[var(--ease-out)]",
        "focus:shadow-[inset_0_0_0_1.5px_var(--muted)]",
        "aria-invalid:shadow-[inset_0_0_0_1.5px_var(--error-ink)]",
        "disabled:pointer-events-none disabled:opacity-(--disabled)",
        "file:text-ink file:mr-2 file:border-0 file:bg-transparent file:text-sm",
        className,
      )}
      {...props}
    />
  );
}

export { Input };
