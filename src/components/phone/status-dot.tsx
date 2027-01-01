"use client";

const R = 5;
const C = 2 * Math.PI * R;

/**
 * Status by form, never by hue: a solid disc runs, a filling ring starts, a
 * dashed ring is stopping, an empty ring is stopped, a struck ring failed. A
 * running disc keeps a slow ring breathing out of it, which is the only
 * motion here and means "live".
 */
export function StatusDot({
  status,
  progress = 0,
  size = 12,
}: {
  status: "running" | "booting" | "stopping" | "stopped" | "error";
  /** 0..1, shown while booting. */
  progress?: number;
  size?: number;
}) {
  return (
    <svg
      viewBox="0 0 14 14"
      width={size}
      height={size}
      aria-hidden="true"
      className="shrink-0 overflow-visible"
    >
      {status === "running" ? (
        <>
          <circle
            cx="7"
            cy="7"
            r={R}
            className="live-ring"
            fill="currentColor"
          />
          <circle cx="7" cy="7" r={R} fill="currentColor" />
        </>
      ) : (
        <circle
          cx="7"
          cy="7"
          r={R}
          fill="none"
          stroke={status === "booting" ? "var(--track)" : "currentColor"}
          strokeDasharray={status === "stopping" ? "2.6 2" : undefined}
          strokeWidth="1.6"
        />
      )}
      {status === "booting" ? (
        <circle
          cx="7"
          cy="7"
          r={R}
          fill="none"
          stroke="currentColor"
          strokeWidth="1.6"
          strokeLinecap="round"
          strokeDasharray={C}
          strokeDashoffset={C * (1 - Math.max(0.08, progress))}
          transform="rotate(-90 7 7)"
          className="status-arc"
        />
      ) : null}
      {status === "error" ? (
        <path
          d="M3.5 10.5 10.5 3.5"
          stroke="currentColor"
          strokeWidth="1.6"
          strokeLinecap="round"
        />
      ) : null}
    </svg>
  );
}
