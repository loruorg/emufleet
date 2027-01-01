"use client";

import { useState } from "react";
import { useTranslation } from "react-i18next";

import { useApi } from "@/components/connect/use-api";
import { Copy } from "@/components/icons";
import {
  APP_PLACEHOLDER,
  canTry,
  EXAMPLES,
  type Example,
  LANGUAGE_LABELS,
  LANGUAGES,
  type Language,
  snippet,
} from "@/components/integrations/snippets";
import { Group, Pill, Row, Screen } from "@/components/phone/screen";
import { CopyButton } from "@/components/settings/primitives";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Failure } from "@/components/ui/states";
import { useCompatApps } from "@/hooks/use-compat";
import { messageOf } from "@/lib/message";
import { showErrorToast, showSuccessToast } from "@/lib/toast-utils";
import { API_DEFAULT_PORT } from "@/types/api";
import {
  type IntegrationTried,
  integrationsSaveOpenApi,
  integrationsTry,
} from "@/types/integrations";

/**
 * Ready requests against the local API in five languages. Each one reads the
 * token from the token file when it runs, so neither the view nor a copy
 * holds it. Reads can be sent from here, and the OpenAPI document can be
 * copied by address or saved as a file.
 */
export function ExamplesScreen() {
  const { t } = useTranslation();
  const api = useApi();
  const apps = useCompatApps();
  const [language, setLanguage] = useState<Language>("curl");
  const [saving, setSaving] = useState(false);

  const port = api.status?.port ?? API_DEFAULT_PORT;
  const baseUrl = api.status?.url ?? `http://127.0.0.1:${port}`;
  const running = api.status?.running ?? false;
  const app = apps[0]?.name ?? APP_PLACEHOLDER;
  const openapiUrl = `${baseUrl}/v1/openapi.json`;

  const tokenFile = api.status?.token_path ?? "";
  const copy = async (example: Example, title: string) => {
    try {
      await navigator.clipboard.writeText(
        snippet(language, example, { baseUrl, tokenFile, app }),
      );
      showSuccessToast(t("integrations.examples.copied"));
    } catch (failure) {
      showErrorToast(
        t("integrations.copyFailed"),
        `${title}: ${messageOf(failure)}`,
      );
    }
  };

  const save = async () => {
    setSaving(true);
    try {
      const path = await integrationsSaveOpenApi();
      showSuccessToast(t("integrations.examples.saved", { path }));
    } catch (failure) {
      showErrorToast(t("integrations.examples.saveFailed"), messageOf(failure));
    } finally {
      setSaving(false);
    }
  };

  const card = (example: Example) => (
    <ExampleCard
      key={example.id}
      example={example}
      shown={snippet(language, example, { baseUrl, tokenFile, app })}
      running={running}
      onCopy={(title) => void copy(example, title)}
    />
  );

  return (
    <Screen
      title={t("integrations.examples.title")}
      subtitle={<span className="font-data">{baseUrl}</span>}
      toolbar={
        <div className="inset-group">
          <Row label={t("integrations.examples.language")}>
            <Select
              value={language}
              onValueChange={(next) => setLanguage(next as Language)}
            >
              <SelectTrigger
                size="sm"
                aria-label={t("integrations.examples.language")}
                className="bg-raised hover:bg-raised-hover w-auto rounded-full pl-3.5"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent align="end">
                {LANGUAGES.map((value) => (
                  <SelectItem key={value} value={value}>
                    {LANGUAGE_LABELS[value]}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </Row>
        </div>
      }
    >
      <p className="text-muted px-5 pb-4 text-xs leading-relaxed">
        {t("integrations.examples.tokenWarning")}{" "}
        {running ? "" : t("integrations.examples.apiOff")}
      </p>

      <Group
        title={t("integrations.examples.rest")}
        footer={
          apps.length > 0
            ? t("integrations.examples.appNote")
            : t("integrations.examples.appPlaceholder")
        }
      >
        {EXAMPLES.filter((example) => example.group === "rest").map(card)}
      </Group>

      <Group title={t("integrations.examples.mcp")}>
        {EXAMPLES.filter((example) => example.group === "mcp").map(card)}
      </Group>

      <Group
        title={t("integrations.examples.openapi")}
        footer={t("integrations.examples.openapiFooter")}
      >
        <Row
          label={t("integrations.examples.openapiUrl")}
          description={
            <span className="font-data [overflow-wrap:anywhere]">
              {openapiUrl}
            </span>
          }
        >
          <CopyButton
            value={openapiUrl}
            label={t("integrations.examples.copyUrl")}
          />
        </Row>
        <Row
          label={t("integrations.examples.file")}
          description={t("integrations.examples.fileDescription")}
        >
          <Pill
            size="sm"
            tone="soft"
            disabled={saving}
            aria-busy={saving || undefined}
            onClick={() => void save()}
          >
            {saving
              ? t("integrations.examples.saving")
              : t("integrations.examples.save")}
          </Pill>
        </Row>
      </Group>
    </Screen>
  );
}

function ExampleCard({
  example,
  shown,
  running,
  onCopy,
}: {
  example: Example;
  shown: string;
  running: boolean;
  onCopy: (title: string) => void;
}) {
  const { t } = useTranslation();
  const title = t(`integrations.examples.items.${example.id}.title`);
  const [trying, setTrying] = useState(false);
  const [result, setResult] = useState<IntegrationTried | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const { path } = example;

  const run = async () => {
    setTrying(true);
    setFailure(null);
    try {
      setResult(await integrationsTry(path));
    } catch (error) {
      setResult(null);
      setFailure(messageOf(error));
    } finally {
      setTrying(false);
    }
  };

  return (
    <div
      role="group"
      aria-label={title}
      data-example={example.id}
      className="group-row px-4 py-3.5"
    >
      <div className="flex items-baseline gap-2">
        <span className="font-data text-muted shrink-0 text-[0.625rem] tracking-[0.08em] uppercase">
          {example.method}
        </span>
        <p className="text-ink min-w-0 flex-1 text-base leading-5">{title}</p>
      </div>
      <p className="text-muted mt-0.5 text-xs leading-4">
        {t(`integrations.examples.items.${example.id}.description`)}
      </p>
      <p className="font-data text-faint mt-1 text-[0.6875rem] [overflow-wrap:anywhere]">
        {path}
      </p>
      <pre className="font-data bg-sunken text-ink mt-3 overflow-auto rounded-2xl p-3.5 text-[0.6875rem] leading-relaxed whitespace-pre-wrap [overflow-wrap:anywhere] [tab-size:2]">
        {shown}
      </pre>
      <div className="mt-3 flex justify-end gap-2">
        {canTry(example) ? (
          <Pill
            size="sm"
            tone="soft"
            disabled={!running || trying}
            aria-busy={trying || undefined}
            aria-label={t("integrations.examples.tryAria", { title })}
            onClick={() => void run()}
          >
            {trying
              ? t("integrations.examples.trying")
              : t("integrations.examples.tryIt")}
          </Pill>
        ) : null}
        <Pill
          size="sm"
          tone="soft"
          aria-label={t("integrations.examples.copyAria", { title })}
          onClick={() => onCopy(title)}
        >
          <Copy className="size-4" />
          {t("integrations.examples.copy")}
        </Pill>
      </div>
      {failure ? (
        <div className="mt-3">
          <Failure title={title} detail={failure} />
        </div>
      ) : null}
      {result ? (
        <div className="mt-3" aria-live="polite">
          <p className="font-data text-ink flex gap-3 text-xs">
            <span>
              {t("integrations.examples.status")} {result.status}
            </span>
            <span className="text-muted">
              {t("integrations.examples.time", { ms: result.ms })}
            </span>
          </p>
          <pre className="font-data bg-sunken text-ink mt-2 max-h-72 overflow-auto rounded-2xl p-3.5 text-[0.6875rem] leading-relaxed whitespace-pre-wrap [overflow-wrap:anywhere]">
            {result.body}
          </pre>
          {result.truncated ? (
            <p className="text-muted mt-1.5 text-xs">
              {t("integrations.examples.truncated")}
            </p>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
