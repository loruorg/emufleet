"use client";

import { openUrl } from "@tauri-apps/plugin-opener";
import { type ReactNode, useState } from "react";
import { useTranslation } from "react-i18next";

import { LicenceSheet } from "@/components/onboarding/licence-sheet";
import { useCompatStatus } from "@/hooks/use-compat";
import { messageOf } from "@/hooks/use-fleet";
import { formatBytes } from "@/lib/format";
import { showErrorToast } from "@/lib/toast-utils";
import { cn } from "@/lib/utils";

/**
 * What an app brings along, wherever an app can be added: a drop starts the
 * download at once, so its size and Google's terms are read before it.
 * Nothing once all of it is here.
 */
export function FirstAppNote({ className }: { className?: string }) {
  const { t } = useTranslation();
  const status = useCompatStatus();
  const [reading, setReading] = useState(false);
  if (!status?.supported) return null;
  const { ready, downloadBytes, browserBytes, browserTerms } = status;
  if (ready && !browserBytes) return null;

  return (
    <div
      className={cn(
        "text-muted flex flex-col gap-2 text-center text-xs text-pretty",
        className,
      )}
    >
      {ready ? null : (
        <p>
          {downloadBytes
            ? t("compat.first.size", { size: formatBytes(downloadBytes) })
            : t("compat.first.noSize")}{" "}
          {t("onboarding.licence")}{" "}
          <Terms onPress={() => setReading(true)}>
            {t("onboarding.readLicence")}
          </Terms>
          <LicenceSheet
            subject="apps"
            open={reading}
            onOpenChange={setReading}
          />
        </p>
      )}
      {browserBytes ? (
        <p>
          {t(browserKey(ready, status.version !== null), {
            size: formatBytes(browserBytes),
          })}
          {browserTerms ? (
            <>
              {" "}
              {t("compat.first.terms")}{" "}
              <Terms
                onPress={() =>
                  void openUrl(browserTerms).catch((cause) =>
                    showErrorToast(
                      t("compat.add.linkFailed"),
                      messageOf(cause),
                    ),
                  )
                }
              >
                {t("compat.first.readTerms")}
              </Terms>
            </>
          ) : null}
        </p>
      ) : null}
    </div>
  );
}

/** Before BareAPK is here, nobody knows if the computer has a browser. */
function browserKey(ready: boolean, isKnown: boolean): string {
  if (ready) return "compat.first.browserLater";
  return isKnown ? "compat.first.browser" : "compat.first.browserMaybe";
}

function Terms({
  onPress,
  children,
}: {
  onPress: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      onClick={onPress}
      className="text-ink underline underline-offset-2"
    >
      {children}
    </button>
  );
}
