"use client";

import dynamic from "next/dynamic";
import { useTheme } from "next-themes";
import {
  Component,
  type ReactNode,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { useTranslation } from "react-i18next";

import {
  bodySizeFor,
  fitBox,
  modelName,
  physicalSize,
  screenMm,
} from "@/components/create/geometry";
import type { Projected } from "@/components/create/stage-scene";
import { useMotionReduced } from "@/hooks/use-motion-preference";
import type { DevicePreset } from "@/types/device";

const StageScene = dynamic(() => import("@/components/create/stage-scene"), {
  ssr: false,
  loading: () => null,
});

export interface StageProps {
  preset: DevicePreset | null;
  /** CSS height of the stage. */
  height: string;
  /** False on a screen that is leaving: no WebGL context for 300 ms of slide. */
  live: boolean;
  /** True while this screen is the one in front. */
  onTop: boolean;
  /** Any change turns the slab to show its side. */
  turn?: string;
  /** 0..1 progress of a running create. */
  glow?: number;
  /** Share of the stage height the slab fills. */
  fill?: number;
  /** Overlaid in the top-left corner: a spec block. */
  children?: ReactNode;
}

/**
 * The live preview: the 3D slab of the model being made. Its real size is
 * in the spec line under the stage and in the stage's accessible name.
 *
 * The canvas is created the first time the stage is in front and kept after,
 * with its frame loop stopped while it is not. Until the canvas exists, and
 * if WebGL is unavailable, a flat outline of the same shape stands in.
 */
export function Stage({
  preset,
  height,
  live,
  onTop,
  turn = "",
  glow = 0,
  fill = 0.64,
  children,
}: StageProps) {
  const { t } = useTranslation();
  const { resolvedTheme } = useTheme();
  const reduced = useMotionReduced();
  const [seen, setSeen] = useState(false);
  const [drawn, setDrawn] = useState(false);
  const drawnRef = useRef(false);

  useEffect(() => {
    if (onTop && live) setSeen(true);
  }, [onTop, live]);

  const size = useMemo(() => bodySizeFor(preset), [preset]);
  const mm = preset ? screenMm(preset) : null;

  // The first projected frame means the canvas drew; the outline can go.
  const onProject = useCallback((points: Projected | null) => {
    if (!points) return;
    if (!drawnRef.current) {
      drawnRef.current = true;
      setDrawn(true);
    }
  }, []);

  const label = preset
    ? t("create.stage.label", {
        name: modelName(preset),
        width: mm ? mm.width.toFixed(1) : "",
        height: mm ? mm.height.toFixed(1) : "",
        diagonal: physicalSize(preset).diagonalIn.toFixed(1),
      })
    : t("create.stage.empty");

  const canvas = live && seen;

  return (
    <div
      className="create-stage relative overflow-hidden"
      style={{ height }}
      role="img"
      aria-label={label}
    >
      {canvas ? (
        <SceneBoundary fallback={null}>
          <div className="absolute inset-0">
            <StageScene
              size={size}
              foldable={preset?.form_factor === "foldable"}
              active={onTop}
              reduced={reduced}
              dark={resolvedTheme !== "light"}
              turn={turn}
              glow={glow}
              fill={fill}
              onProject={onProject}
            />
          </div>
        </SceneBoundary>
      ) : null}
      {canvas && drawn ? null : <Outline preset={preset} fill={fill} />}

      {children ? (
        <div className="pointer-events-none absolute top-3 left-8">
          {children}
        </div>
      ) : null}
    </div>
  );
}

/** The flat stand-in: the body's outline at the same proportions. */
function Outline({
  preset,
  fill,
}: {
  preset: DevicePreset | null;
  fill: number;
}) {
  const size = bodySizeFor(preset);
  const box = fitBox(size.width * 100, size.height * 100, 100);
  const h = fill * 100;
  const w = (box.width / box.height) * h;
  return (
    <svg
      className="text-faint absolute inset-0 size-full"
      viewBox="0 0 100 100"
      preserveAspectRatio="xMidYMid meet"
      aria-hidden="true"
    >
      <rect
        x={50 - w / 2}
        y={50 - h / 2}
        width={w}
        height={h}
        rx={Math.min(w, h) * 0.13}
        fill="var(--sunken)"
        stroke="currentColor"
        strokeWidth="0.4"
      />
    </svg>
  );
}

/** A canvas that cannot get a WebGL context falls back to the outline. */
class SceneBoundary extends Component<
  { fallback: ReactNode; children: ReactNode },
  { failed: boolean }
> {
  state = { failed: false };

  static getDerivedStateFromError() {
    return { failed: true };
  }

  render() {
    return this.state.failed ? this.props.fallback : this.props.children;
  }
}
