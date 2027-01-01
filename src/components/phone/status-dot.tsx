const R = 5;

/**
 * Status by form, never by hue: a solid disc runs, an empty ring is stopped, a
 * struck ring failed. A running disc keeps a slow ring breathing out of it,
 * which is the only motion here and means "live".
 */
export function StatusDot({
  status,
  size = 12,
}: {
  status: "running" | "stopped" | "error";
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
          stroke="currentColor"
          strokeWidth="1.6"
        />
      )}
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
