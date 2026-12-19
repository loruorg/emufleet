"use client";

/**
 * `adb shell`, labelled for what it is.
 *
 * This is a power-user surface and it says so on the first line, because it is
 * not an allowlist and it never will be. What runs here runs inside a
 * disposable emulator this app created, as an unprivileged shell user.
 *
 * Quoting is the one thing worth a control: with `raw` off every argument is
 * quoted, so a package name containing `;` is one odd argument rather than two
 * commands. With it on, the device's own `sh` splits the line, which is what a
 * pipeline needs.
 */

import { invoke } from "@tauri-apps/api/core";
import { useCallback, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import {
  Announce,
  SwitchRow,
  VerdictMark,
} from "@/components/inspector/apps/parts";
import { Body, Field, Rows, TextInput } from "@/components/inspector/kit";
import { Pill } from "@/components/phone/screen";
import { Waiting } from "@/components/ui/states";
import type { Device } from "@/types/device";

interface ShellResult {
  exit_code: number | null;
  stdout: string;
  stderr: string;
  truncated: boolean;
}

export function ShellSection({ device }: { device: Device }) {
  const { t } = useTranslation();
  const id = useId();
  const [line, setLine] = useState("");
  const [raw, setRaw] = useState(false);
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<ShellResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [ran, setRan] = useState(0);
  const history = useRef<string[]>([]);
  const cursor = useRef(-1);

  const run = useCallback(async () => {
    const text = line.trim();
    if (text.length === 0) return;
    setBusy(true);
    setError(null);
    setResult(null);
    history.current = [
      text,
      ...history.current.filter((h) => h !== text),
    ].slice(0, 20);
    cursor.current = -1;
    try {
      // Raw sends one line for the device's own `sh` to split; quoted sends the
      // words, each one quoted by the backend.
      const args = raw ? [text] : text.split(/\s+/);
      setResult(
        await invoke<ShellResult>("adb_shell", { id: device.id, args, raw }),
      );
      setRan((value) => value + 1);
    } catch (failure) {
      setError(String(failure));
    } finally {
      setBusy(false);
    }
  }, [device.id, line, raw]);

  if (device.status !== "running") {
    return (
      <Body>
        <p className="text-muted text-sm text-pretty">
          {t("inspectorApps.state.needsRunning")}
        </p>
      </Body>
    );
  }

  const output = result
    ? [result.stdout, result.stderr]
        .filter((part) => part.length > 0)
        .join("\n")
    : "";

  return (
    <Body>
      <Announce
        message={error ?? (result ? t("inspectorApps.shell.title") : null)}
      />

      <p className="text-muted text-sm text-pretty">
        {t("inspectorApps.shell.powerUser")}
      </p>

      <form
        className="flex flex-col gap-2"
        onSubmit={(event) => {
          event.preventDefault();
          void run();
        }}
      >
        <Field label={t("inspectorApps.shell.command")} htmlFor={id}>
          <TextInput
            id={id}
            data
            value={line}
            spellCheck={false}
            autoComplete="off"
            autoCapitalize="off"
            disabled={busy}
            placeholder={t("inspectorApps.shell.placeholder")}
            onChange={(event) => setLine(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "ArrowUp" && history.current.length > 0) {
                event.preventDefault();
                cursor.current = Math.min(
                  cursor.current + 1,
                  history.current.length - 1,
                );
                setLine(history.current[cursor.current]);
                return;
              }
              if (event.key === "ArrowDown" && cursor.current >= 0) {
                event.preventDefault();
                cursor.current -= 1;
                setLine(
                  cursor.current < 0 ? "" : history.current[cursor.current],
                );
              }
            }}
          />
        </Field>
        <Pill
          type="submit"
          tone="solid"
          size="md"
          className="h-11 w-full"
          disabled={busy || line.trim().length === 0}
        >
          {busy
            ? t("inspectorApps.shell.running")
            : t("inspectorApps.shell.run")}
        </Pill>
      </form>

      <Rows>
        <SwitchRow
          label={t("inspectorApps.shell.raw")}
          hint={t("inspectorApps.shell.rawHint")}
          checked={raw}
          onChange={setRaw}
          disabled={busy}
        />
      </Rows>

      {busy ? <Waiting>{t("inspectorApps.shell.running")}</Waiting> : null}

      {error ? (
        <p
          role="alert"
          className="text-sm font-medium text-pretty break-words"
          style={{ color: "var(--error-ink)" }}
        >
          {error}
        </p>
      ) : null}

      {result ? (
        <div key={ran} className="sec-arrive flex flex-col gap-2">
          <div className="flex items-center gap-2">
            <VerdictMark ok={result.exit_code === 0} size={16} />
            <span className="font-data text-ink text-sm">
              {t("inspectorApps.shell.exit", { code: result.exit_code ?? "?" })}
            </span>
            {result.truncated ? (
              <span className="text-muted text-xs">
                {t("inspectorApps.shell.truncated")}
              </span>
            ) : null}
          </div>
          {output.length > 0 ? (
            <pre className="apps-well font-data text-ink max-h-72 overflow-auto p-3 text-xs leading-5 whitespace-pre">
              {output}
            </pre>
          ) : (
            <p className="text-muted text-sm">
              {t("inspectorApps.shell.noOutput")}
            </p>
          )}
        </div>
      ) : null}
    </Body>
  );
}
