"use client";

import { Component, type ReactNode } from "react";

import { Failure } from "@/components/ui/states";
import i18n from "@/i18n";

/**
 * A wall between one surface and the rest of the app.
 *
 * Every surface renders data that came off the wire. Without a boundary, one
 * unexpected shape in one of them takes the whole window to a blank page.
 * With it, a failure costs its own part of the column and says so, with the
 * name of the surface and the error, and everything else keeps running.
 */
interface BoundaryProps {
  /** Named in the failure line, so the report says which surface broke. */
  label: string;
  /** Reset the boundary when this changes, such as the id of an app. */
  resetKey?: string;
  /**
   * Render the failure as one short inline string instead of the full card.
   *
   * Required wherever the boundary sits INSIDE an interactive element. The
   * section-header summary slot lives inside the header's own `<button>`, and
   * the full card carries a retry button - nesting one button in another is
   * invalid HTML, collapses the header row, and leaves a control that cannot
   * be clicked. The body boundary keeps the full card and its retry.
   */
  compact?: boolean;
  children: ReactNode;
}

interface BoundaryState {
  message: string | null;
  resetKey?: string;
}

export class SurfaceBoundary extends Component<BoundaryProps, BoundaryState> {
  state: BoundaryState = { message: null };

  static getDerivedStateFromError(error: unknown): Partial<BoundaryState> {
    return { message: error instanceof Error ? error.message : String(error) };
  }

  static getDerivedStateFromProps(
    props: BoundaryProps,
    state: BoundaryState,
  ): Partial<BoundaryState> | null {
    // What failed for one app can work for the next one.
    if (props.resetKey !== state.resetKey) {
      return { message: null, resetKey: props.resetKey };
    }
    return null;
  }

  componentDidCatch(error: unknown) {
    console.error(`[${this.props.label}]`, error);
  }

  render() {
    if (this.state.message === null) return this.props.children;
    // Inside an interactive slot the failure has to stay inert and tiny: no
    // wrapper padding to break the row height, and no nested control. The
    // body boundary below still offers the retry, so the way out is one
    // click away rather than gone.
    if (this.props.compact) {
      return (
        <span className="text-[color:var(--error-ink)]">
          {i18n.t("shell.surface.failedShort")}
        </span>
      );
    }
    // The same failure treatment every surface uses, so a section that broke
    // does not look like it came from a different application than the ones
    // above and below it. And there is a way out: the read that threw is
    // usually one bad shape off the wire, and the next one is often fine.
    return (
      <div className="px-4 py-3">
        <Failure
          title={i18n.t("shell.surface.failed", { surface: this.props.label })}
          detail={this.state.message}
          action={i18n.t("shell.surface.retry")}
          onAction={() => this.setState({ message: null })}
        />
      </div>
    );
  }
}
