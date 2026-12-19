"use client";

/**
 * Who made this, which build it is, and under what terms it and the projects
 * it carries are used. The licence texts are legal text and stay verbatim in
 * English; they mirror `LICENSE` and `THIRD_PARTY_NOTICES.md` at the root of
 * the repository, and must change with them.
 */

import { getVersion } from "@tauri-apps/api/app";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

import { EggCountRow } from "@/components/eggs/list";
import { Logo } from "@/components/icons";
import { Group, Row, Screen } from "@/components/phone/screen";
import { FactRow } from "@/components/settings/primitives";
import { useShell } from "@/components/shell/shell-context";
import { UpdateRows } from "@/components/updater/about-rows";
import { NO_VALUE } from "@/lib/format";

const MIT_BODY = `Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.`;

const OWN_COPYRIGHT = [
  "Copyright (c) 2026 Internet Technology Services LLC",
  "Copyright (c) 2022 Kevin Xiao",
];

interface Notice {
  /** Key under `settings.about.uses`. */
  id: "boringtun" | "smoltcp" | "shadowsocks" | "grpc" | "tonic" | "xray";
  name: string;
  version: string | null;
  licence: string;
  copyright: string | null;
  source: string;
  /** The full MIT text applies and is shown with the notice. */
  mit: boolean;
}

const NOTICES: readonly Notice[] = [
  {
    id: "boringtun",
    name: "boringtun",
    version: "0.7.1",
    licence: "BSD-3-Clause",
    copyright: "Copyright (c) 2019 Cloudflare, Inc.",
    source: "github.com/cloudflare/boringtun",
    mit: false,
  },
  {
    id: "smoltcp",
    name: "smoltcp",
    version: "0.14",
    licence: "0BSD",
    copyright: null,
    source: "github.com/smoltcp-rs/smoltcp",
    mit: false,
  },
  {
    id: "shadowsocks",
    name: "shadowsocks-rust",
    version: "1.25",
    licence: "MIT",
    copyright: "Copyright (c) 2017 Y. T. CHUNG",
    source: "github.com/shadowsocks/shadowsocks-rust",
    mit: true,
  },
  {
    id: "grpc",
    name: "Android Emulator gRPC service definition",
    version: "36.2.12",
    licence: "Apache-2.0",
    copyright: "Copyright (C) 2018 The Android Open Source Project",
    source: "android.googlesource.com/platform/external/qemu",
    mit: false,
  },
  {
    id: "tonic",
    name: "tonic and prost",
    version: "0.14",
    licence: "MIT, Apache-2.0",
    copyright: null,
    source: "github.com/hyperium/tonic",
    mit: false,
  },
  {
    id: "xray",
    name: "Xray-core",
    version: "26.10.21",
    licence: "MPL-2.0",
    copyright: null,
    source: "github.com/XTLS/Xray-core",
    mit: false,
  },
];

/** The running build's version, from the Tauri app plugin. Null until read. */
function useAppVersion(): string | null {
  const [version, setVersion] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    getVersion()
      .then((value) => {
        if (live) setVersion(value);
      })
      .catch(() => {
        if (live) setVersion(null);
      });
    return () => {
      live = false;
    };
  }, []);
  return version;
}

/* -------------------------------------------------------------------------
 * The root's group
 * ---------------------------------------------------------------------- */

export function AboutGroup() {
  const { t } = useTranslation();
  const { push } = useShell();
  const version = useAppVersion();

  return (
    <Group title={t("settings.groups.about")}>
      <div className="group-row flex items-center gap-3.5 px-4 py-4">
        <span className="text-ink bg-raised lip grid size-12 shrink-0 place-items-center rounded-md">
          <Logo className="size-7" />
        </span>
        <span className="min-w-0 flex-1">
          <span className="font-display text-ink block text-lg leading-6 tracking-[0.04em] uppercase">
            {t("shell.appName")}
          </span>
          <span className="text-muted block text-xs leading-4 text-pretty">
            {t("shell.settings.tagline")}
          </span>
        </span>
      </div>
      <Row
        label={t("settings.about.version")}
        numeric={version !== null}
        detail={<span data-egg="version">{version ?? NO_VALUE}</span>}
      />
      <UpdateRows />
      <EggCountRow />
      <Row
        label={t("settings.about.licence")}
        detail="MIT"
        onPress={() => push("settings.licence")}
      />
      <Row
        label={t("settings.about.notices")}
        detail={String(NOTICES.length)}
        onPress={() => push("settings.notices")}
      />
    </Group>
  );
}

/* -------------------------------------------------------------------------
 * Pushed screens
 * ---------------------------------------------------------------------- */

export function LicenceScreen() {
  const { t } = useTranslation();
  return (
    <Screen title={t("settings.about.licence")} subtitle="MIT">
      <Group>
        <LegalText heading={["MIT License", ...OWN_COPYRIGHT]} />
      </Group>
    </Screen>
  );
}

export function NoticesScreen() {
  const { t } = useTranslation();
  return (
    <Screen
      title={t("settings.about.notices")}
      subtitle={t("settings.about.noticesSubtitle")}
    >
      {NOTICES.map((notice) => (
        <Group
          key={notice.id}
          title={notice.name}
          footer={
            <span className="font-data break-all select-text">
              {notice.source}
            </span>
          }
        >
          {notice.version ? (
            <FactRow
              label={t("settings.about.noticeVersion")}
              value={notice.version}
            />
          ) : null}
          <FactRow
            label={t("settings.about.noticeLicence")}
            value={notice.licence}
          />
          {notice.copyright ? (
            <FactRow
              stacked
              label={t("settings.about.noticeCopyright")}
              value={notice.copyright}
            />
          ) : null}
          <div className="group-row text-ink px-4 py-3 text-sm text-pretty">
            {t(`settings.about.uses.${notice.id}`)}
          </div>
          {notice.mit ? <LegalText heading={["MIT License"]} /> : null}
        </Group>
      ))}
    </Screen>
  );
}

/** The paragraphs of the MIT text, unwrapped so they reflow to the column. */
const MIT_PARAGRAPHS = MIT_BODY.split("\n\n").map((paragraph) =>
  paragraph.replace(/\n/g, " "),
);

/** Licence text: the heading lines as written, then the MIT terms reflowed. */
function LegalText({ heading }: { heading: string[] }) {
  return (
    <div className="group-row text-muted flex flex-col gap-3 px-4 py-3.5 text-xs leading-relaxed select-text">
      <p className="text-ink whitespace-pre-line">{heading.join("\n")}</p>
      {MIT_PARAGRAPHS.map((paragraph) => (
        <p key={paragraph.slice(0, 24)} className="text-pretty">
          {paragraph}
        </p>
      ))}
    </div>
  );
}
