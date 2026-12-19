"use client";

import { useEffect, useId, useState } from "react";
import { useTranslation } from "react-i18next";

import { Restart } from "@/components/icons";
import {
  acceptLicence,
  reloadLedger,
  revokeLicence,
  useLedger,
} from "@/components/images/library-store";
import { LIBRARY } from "@/components/images/view-state";
import { Group, Pill, Row, Screen } from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";

/**
 * The SDK licences.
 *
 * Gradle and Android Studio refuse an SDK whose licences are not accepted.
 * This is a legal surface, so it behaves like one: the full text is shown,
 * consent is never pre-checked and never carried from one licence to the
 * next, and an acceptance can be withdrawn.
 */
export function LicencesScreen() {
  const { t } = useTranslation();
  const { sdk, push } = useShell();
  const sdkPath = sdk?.ready ? sdk.sdk_path : null;
  const ledger = useLedger(sdkPath);
  const accepted = ledger.licences.filter((row) => row.accepted).length;

  return (
    <Screen
      title={t("library.licences.title")}
      subtitle={
        ledger.state === "ready"
          ? t("library.licences.count", {
              accepted,
              total: ledger.licences.length,
            })
          : undefined
      }
    >
      {ledger.state === "loading" ? (
        <Group>
          <Row label={t("library.licences.loading")} />
        </Group>
      ) : ledger.state === "error" ? (
        <Group title={t("library.home.problem")}>
          <Row label={t("library.licences.error")} description={ledger.error} />
          <div className="group-row px-4 py-3">
            <Pill size="sm" onClick={() => void reloadLedger()}>
              <Restart className="size-4" />
              {t("library.home.retry")}
            </Pill>
          </div>
        </Group>
      ) : ledger.licences.length === 0 ? (
        <Group>
          <Row label={t("library.licences.empty")} />
        </Group>
      ) : (
        <Group footer={t("library.licences.lead")}>
          {ledger.licences.map((licence) => (
            <Row
              key={licence.id}
              label={<span className="font-data text-sm">{licence.id}</span>}
              description={t("library.licences.packages", {
                count: licence.packages.length,
              })}
              detail={
                licence.accepted
                  ? t("library.licences.accepted")
                  : t("library.licences.notAccepted")
              }
              onPress={() => push(LIBRARY.licence, { id: licence.id })}
            />
          ))}
        </Group>
      )}
    </Screen>
  );
}

export function LicenceScreen({ id }: { id: string }) {
  const { t } = useTranslation();
  const { sdk } = useShell();
  const sdkPath = sdk?.ready ? sdk.sdk_path : null;
  const ledger = useLedger(sdkPath);
  const licence = ledger.licences.find((row) => row.id === id) ?? null;
  const [consented, setConsented] = useState(false);
  const box = useId();
  const writing = ledger.writing === id;

  // Consent never survives an acceptance being withdrawn or recorded.
  const accepted = licence?.accepted;
  useEffect(() => {
    void accepted;
    setConsented(false);
  }, [accepted]);

  return (
    <Screen
      title={t("library.licence.title")}
      subtitle={<span className="font-data">{id}</span>}
    >
      {!licence ? (
        <Group>
          <Row
            label={
              ledger.state === "loading"
                ? t("library.licences.loading")
                : t("library.licence.gone")
            }
          />
        </Group>
      ) : (
        <>
          <div className="px-5 pb-5" aria-live="polite">
            <p className="text-ink text-sm">
              {licence.accepted
                ? t("library.licence.acceptedLine")
                : t("library.licence.pendingLine")}
            </p>
            {licence.accepted ? (
              <>
                <p className="font-data text-muted mt-1 text-xs break-all">
                  {licence.hash}
                </p>
                <Pill
                  tone="soft"
                  className="mt-3"
                  disabled={writing}
                  aria-busy={writing}
                  onClick={() => void revokeLicence(licence)}
                >
                  {writing
                    ? t("library.licence.revoking")
                    : t("library.licence.revoke")}
                </Pill>
              </>
            ) : null}
            {ledger.writeError ? (
              <p className="text-ink mt-3 text-xs leading-relaxed break-words">
                {t("library.licence.writeFailed", {
                  error: ledger.writeError,
                })}
              </p>
            ) : null}
          </div>

          <Group title={t("library.licence.text")}>
            <div className="group-row px-4 py-3.5">
              <p className="text-ink text-xs leading-relaxed whitespace-pre-wrap">
                {licence.text}
              </p>
            </div>
          </Group>

          {licence.accepted ? null : (
            <div className="px-5 pb-6">
              <label
                htmlFor={box}
                className="text-ink flex cursor-pointer items-start gap-3 text-sm"
              >
                <input
                  id={box}
                  type="checkbox"
                  checked={consented}
                  disabled={writing}
                  onChange={(event) => setConsented(event.target.checked)}
                  className="sr-only"
                />
                <span
                  aria-hidden="true"
                  className={
                    consented
                      ? "lib-check bg-ink mt-px grid size-5 shrink-0 place-items-center rounded-[6px]"
                      : "lib-check bg-panel mt-px grid size-5 shrink-0 place-items-center rounded-[6px] shadow-[inset_0_0_0_1.5px_var(--muted)]"
                  }
                >
                  <svg
                    aria-hidden="true"
                    viewBox="0 0 20 20"
                    className="size-4"
                    fill="none"
                    stroke="var(--ground)"
                    strokeWidth={2.4}
                    strokeLinecap="round"
                    strokeLinejoin="round"
                  >
                    <path d="m5 10.5 3.2 3.2 6.8-7.4" pathLength={1} />
                  </svg>
                </span>
                <span className="text-pretty">
                  {t("library.licence.confirm")}
                </span>
              </label>
              <Pill
                tone="solid"
                size="lg"
                className="mt-4 w-full"
                disabled={!consented || writing}
                aria-busy={writing}
                onClick={() => void acceptLicence(licence)}
              >
                {writing
                  ? t("library.licence.accepting")
                  : t("library.licence.accept")}
              </Pill>
            </div>
          )}
        </>
      )}
    </Screen>
  );
}
