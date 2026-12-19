"use client";

import { Failure as SharedFailure, Waiting } from "@/components/ui/states";

/**
 * The three states a data surface is not allowed to skip.
 *
 * The surface this replaces destructured its arrays and dropped every loading
 * flag, so a cold start rendered a confident empty state, and it swallowed
 * failures into `console.error` — which a production build strips. Loading says
 * it is loading, a failure says what failed in the backend's own words and
 * offers the one useful action, and an empty state says what would fill it.
 */

/** A read in progress, with the reason. */
export function Loading({ label }: { label: string }) {
  return (
    <div className="px-4 py-6">
      <Waiting>{label}</Waiting>
    </div>
  );
}

export interface FailureProps {
  title: string;
  /** The Tauri command that failed. Data, so it is set in the data face. */
  command: string;
  message: string;
  action: string;
  onAction: () => void;
}

/**
 * A pane that could not load. The backend's own sentence, the command that
 * produced it, and the one useful action.
 */
export function Failure({
  title,
  command,
  message,
  action,
  onAction,
}: FailureProps) {
  return (
    <div className="flex flex-col items-start gap-1.5 px-4 py-6">
      <SharedFailure
        title={title}
        detail={message}
        action={action}
        onAction={onAction}
      />
      <p className="font-data text-faint text-micro break-all">{command}</p>
    </div>
  );
}
