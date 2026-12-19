import type { SVGProps } from "react";

export type IconProps = SVGProps<SVGSVGElement> & {
  /** Stroke weight for open details; filled silhouettes stay constant. */
  weight?: number;
};

/** Twenty-unit drawings, rounded returns, open cuts, and inherited ink. */
export function Mark({ weight = 1.7, children, ...props }: IconProps) {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      width="20"
      height="20"
      viewBox="0 0 20 20"
      fill="none"
      stroke="currentColor"
      strokeWidth={weight}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
      {...props}
    >
      {children}
    </svg>
  );
}
