import { cn } from "@/lib/utils";

/** Three work lanes. Only a pending command mounts this mark. */
export function PendingMark({ className }: { className?: string }) {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      width="20"
      height="20"
      viewBox="0 0 20 20"
      fill="currentColor"
      aria-hidden="true"
      focusable="false"
      className={cn("pending-mark shrink-0", className)}
    >
      <path d="M5 3h12l-3 3H3V5a2 2 0 0 1 2-2Z" />
      <path d="M3 8.5h14l-3 3H3Z" />
      <path d="M3 14h14l-3 3H5a2 2 0 0 1-2-2Z" />
    </svg>
  );
}
