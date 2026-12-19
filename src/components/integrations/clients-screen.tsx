"use client";

import { useCallback, useState } from "react";
import { useTranslation } from "react-i18next";

import { useApi } from "@/components/connect/use-api";
import { Copy } from "@/components/icons";
import { ClientGlyph } from "@/components/integrations/client-glyph";
import {
  type PreviewAsk,
  PreviewSheet,
} from "@/components/integrations/preview-sheet";
import { manualEntry } from "@/components/integrations/snippets";
import { useIntegrations } from "@/components/integrations/use-integrations";
import { Group, Pill, Screen } from "@/components/phone/screen";
import { PathText, Segmented } from "@/components/settings/primitives";
import { Failure } from "@/components/ui/states";
import { messageOf } from "@/hooks/use-fleet";
import { showErrorToast, showSuccessToast } from "@/lib/toast-utils";
import { API_DEFAULT_PORT } from "@/types/api";
import {
  type IntegrationCategory,
  type IntegrationClient,
  type IntegrationInstalled,
  type IntegrationState,
  integrationState,
  integrationsAdd,
  integrationsAddAll,
  integrationsRemove,
  integrationsRemoveAll,
  integrationsUpdate,
} from "@/types/integrations";

const CATEGORIES: IntegrationCategory[] = [
  "desktop-app",
  "editor",
  "editor-extension",
  "cli",
];

/** Clients with a short note under their row. */
const NOTES = new Set(["pi", "crush", "continue", "kiro"]);

const MASK = "••••••••••••";

/** Installed clients first, each half in the registry's order. */
function ordered(clients: IntegrationClient[]): IntegrationClient[] {
  const found = clients.filter((client) => client.detected || client.connected);
  const missing = clients.filter(
    (client) => !client.detected && !client.connected,
  );
  return [...found, ...missing];
}

/** Clients "add to all" would change: found, and not current. */
function pending(clients: IntegrationClient[]): IntegrationClient[] {
  return clients.filter(
    (client) => client.detected && integrationState(client) !== "added",
  );
}

/**
 * Every supported AI client, grouped by kind, with one action each: add,
 * update or remove EmuFleet in the client's own config file. Each write,
 * one client or all, first shows the lines it changes and waits for a yes.
 */
export function ClientsScreen() {
  const { t } = useTranslation();
  const api = useApi();
  const { clients, error, reload, replace } = useIntegrations();
  const [busy, setBusy] = useState<ReadonlySet<string>>(new Set());
  const [failures, setFailures] = useState<Record<string, string>>({});
  const [addingAll, setAddingAll] = useState(false);
  const [asking, setAsking] = useState<PreviewAsk | null>(null);

  const mark = useCallback((ids: string[], on: boolean) => {
    setBusy((prev) => {
      const next = new Set(prev);
      for (const id of ids) {
        if (on) next.add(id);
        else next.delete(id);
      }
      return next;
    });
  }, []);

  const fail = useCallback((id: string, sentence: string | null) => {
    setFailures((prev) => {
      const next = { ...prev };
      if (sentence) next[id] = sentence;
      else delete next[id];
      return next;
    });
  }, []);

  const reportApi = useCallback(
    (result: { apiTurnedOn: boolean; apiError: string | null }) => {
      if (result.apiError) {
        showErrorToast(
          t("integrations.clients.apiNotRunning", { error: result.apiError }),
        );
      }
    },
    [t],
  );

  const act = useCallback(
    async (client: IntegrationClient, state: IntegrationState) => {
      mark([client.id], true);
      fail(client.id, null);
      try {
        if (state === "added") {
          replace(await integrationsRemove(client.id));
          showSuccessToast(
            t("integrations.clients.removed", { name: client.name }),
          );
          return;
        }
        const result: IntegrationInstalled =
          state === "stale"
            ? await integrationsUpdate(client.id)
            : await integrationsAdd(client.id);
        replace(result.client);
        showSuccessToast(
          t(
            state === "stale"
              ? "integrations.clients.updated"
              : "integrations.clients.added",
            { name: client.name },
          ),
          result.apiTurnedOn
            ? t("integrations.clients.apiTurnedOn")
            : undefined,
        );
        reportApi(result);
      } catch (failure) {
        fail(client.id, messageOf(failure));
      } finally {
        mark([client.id], false);
        void api.reload();
      }
    },
    [mark, fail, replace, reportApi, t, api],
  );

  const addAll = useCallback(async () => {
    if (!clients) return;
    const targets = pending(clients).map((client) => client.id);
    setAddingAll(true);
    mark(targets, true);
    for (const id of targets) fail(id, null);
    try {
      const result = await integrationsAddAll();
      for (const client of result.clients) replace(client);
      for (const failure of result.failed) fail(failure.id, failure.error);
      if (result.added.length > 0) {
        showSuccessToast(
          t("integrations.clients.addedMany", { count: result.added.length }),
          result.apiTurnedOn
            ? t("integrations.clients.apiTurnedOn")
            : undefined,
        );
      }
      if (result.failed.length > 0) {
        showErrorToast(
          t("integrations.clients.failedMany", {
            names: result.failed.map((failure) => failure.name).join(", "),
          }),
        );
      }
      reportApi(result);
    } catch (failure) {
      showErrorToast(messageOf(failure));
    } finally {
      mark(targets, false);
      setAddingAll(false);
      void reload();
      void api.reload();
    }
  }, [clients, mark, fail, replace, reportApi, t, reload, api]);

  const removeAll = useCallback(async () => {
    if (!clients) return;
    const targets = clients
      .filter((client) => client.connected)
      .map((client) => client.id);
    setAddingAll(true);
    mark(targets, true);
    try {
      const result = await integrationsRemoveAll();
      for (const client of result.clients) replace(client);
      for (const failure of result.failed) fail(failure.id, failure.error);
      if (result.removed.length > 0) {
        showSuccessToast(
          t("integrations.clients.removedMany", {
            count: result.removed.length,
          }),
        );
      }
      if (result.failed.length > 0) {
        showErrorToast(
          t("integrations.clients.failedMany", {
            names: result.failed.map((failure) => failure.name).join(", "),
          }),
        );
      }
    } catch (failure) {
      showErrorToast(messageOf(failure));
    } finally {
      mark(targets, false);
      setAddingAll(false);
      void reload();
    }
  }, [clients, mark, fail, replace, t, reload]);

  const confirmed = (ask: PreviewAsk) => {
    setAsking(null);
    const client = clients?.find((candidate) => candidate.id === ask.id);
    switch (ask.action) {
      case "addAll":
        void addAll();
        return;
      case "removeAll":
        void removeAll();
        return;
      case "add":
        if (client) void act(client, "ready");
        return;
      case "update":
        if (client) void act(client, "stale");
        return;
      case "remove":
        if (client) void act(client, "added");
        return;
    }
  };

  const ask = (client: IntegrationClient, state: IntegrationState) =>
    setAsking({
      action:
        state === "added" ? "remove" : state === "stale" ? "update" : "add",
      id: client.id,
      name: client.name,
    });

  const found = clients?.filter((c) => c.detected || c.connected) ?? [];
  const added = found.filter((c) => integrationState(c) === "added");
  const connected = clients?.filter((client) => client.connected) ?? [];
  const todo = clients ? pending(clients) : [];
  const apiOn = api.status?.enabled ?? false;

  const subtitle =
    clients === null
      ? t("integrations.clients.loading")
      : found.length === 0
        ? t("integrations.clients.subtitleNone")
        : t("integrations.clients.subtitle", {
            added: added.length,
            found: found.length,
          });

  return (
    <Screen title={t("integrations.clients.title")} subtitle={subtitle}>
      <Group
        footer={
          apiOn
            ? t("integrations.clients.addAllFooter")
            : `${t("integrations.clients.addAllFooter")} ${t("integrations.clients.apiOff")}`
        }
      >
        <div className="flex min-h-14 items-center gap-3 px-4 py-3">
          <p className="text-ink min-w-0 flex-1 text-sm leading-5">
            {clients === null
              ? t("integrations.clients.loading")
              : found.length === 0
                ? t("integrations.clients.addAllNone")
                : todo.length === 0
                  ? t("integrations.clients.addAllDone")
                  : t("integrations.clients.addAllReady", {
                      count: todo.length,
                    })}
          </p>
          <Pill
            tone="solid"
            size="sm"
            disabled={todo.length === 0 || addingAll}
            aria-busy={addingAll || undefined}
            aria-label={t("integrations.clients.addAllAria", {
              count: todo.length,
            })}
            onClick={() => setAsking({ action: "addAll" })}
          >
            {t("integrations.clients.addAll")}
            <span className="font-data">{todo.length}</span>
          </Pill>
        </div>
        {connected.length > 0 ? (
          <div className="group-row flex min-h-14 items-center gap-3 px-4 py-3">
            <p className="text-ink min-w-0 flex-1 text-sm leading-5">
              {t("integrations.clients.removeAllReady", {
                count: connected.length,
              })}
            </p>
            <Pill
              tone="ghost"
              size="sm"
              data-destructive
              disabled={addingAll}
              onClick={() => setAsking({ action: "removeAll" })}
            >
              {t("integrations.clients.removeAll")}
            </Pill>
          </div>
        ) : null}
      </Group>

      <PreviewSheet
        ask={asking}
        onConfirm={confirmed}
        onClose={() => setAsking(null)}
      />

      {error ? (
        <Group>
          <div className="px-4 py-3">
            <Failure
              title={t("integrations.clients.loadFailed")}
              detail={error}
            />
          </div>
        </Group>
      ) : null}

      {clients
        ? CATEGORIES.map((category) => {
            const members = ordered(
              clients.filter((client) => client.category === category),
            );
            if (members.length === 0) return null;
            return (
              <Group
                key={category}
                title={t(`integrations.clients.category.${category}`)}
              >
                {members.map((client) => (
                  <ClientRow
                    key={client.id}
                    client={client}
                    busy={busy.has(client.id)}
                    failure={failures[client.id] ?? null}
                    onAct={(state) => ask(client, state)}
                  />
                ))}
              </Group>
            );
          })
        : null}

      <OtherClient
        mcpUrl={
          api.status?.mcp_url ?? `http://127.0.0.1:${API_DEFAULT_PORT}/mcp`
        }
        bridge={
          api.status?.bridge_path
            ? { command: api.status.bridge_path, args: [] }
            : {
                command: api.status?.app_path ?? "emufleet",
                args: ["--mcp-stdio"],
              }
        }
        revealToken={api.revealToken}
      />
    </Screen>
  );
}

function ClientRow({
  client,
  busy,
  failure,
  onAct,
}: {
  client: IntegrationClient;
  busy: boolean;
  failure: string | null;
  onAct: (state: IntegrationState) => void;
}) {
  const { t } = useTranslation();
  const state = integrationState(client);
  // The state line ticks in when it changes, not when the screen opens.
  const [seen, setSeen] = useState(state);
  const [changed, setChanged] = useState(false);
  if (seen !== state) {
    setSeen(state);
    setChanged(true);
  }
  const sentence = failure ?? client.error;

  const action =
    state === "ready" ? (
      <Pill
        size="sm"
        tone="soft"
        disabled={busy}
        aria-busy={busy || undefined}
        aria-label={t("integrations.clients.addAria", { name: client.name })}
        onClick={() => onAct(state)}
      >
        {t("integrations.clients.add")}
      </Pill>
    ) : state === "stale" ? (
      <Pill
        size="sm"
        tone="soft"
        disabled={busy}
        aria-busy={busy || undefined}
        aria-label={t("integrations.clients.updateAria", { name: client.name })}
        onClick={() => onAct(state)}
      >
        {t("integrations.clients.update")}
      </Pill>
    ) : state === "added" ? (
      <Pill
        size="sm"
        tone="ghost"
        data-destructive
        disabled={busy}
        aria-busy={busy || undefined}
        aria-label={t("integrations.clients.removeAria", { name: client.name })}
        onClick={() => onAct(state)}
      >
        {t("integrations.clients.remove")}
      </Pill>
    ) : null;

  return (
    <div
      role="group"
      aria-label={client.name}
      data-client={client.id}
      data-state={state}
      className="group-row flex min-h-14 items-center gap-3 px-4 py-2.5"
    >
      <ClientGlyph
        name={client.name}
        category={client.category}
        state={state}
      />
      <div className="min-w-0 flex-1">
        <p
          className={
            state === "absent"
              ? "text-muted truncate text-base leading-5"
              : "text-ink truncate text-base leading-5"
          }
        >
          {client.name}
        </p>
        <p className="text-muted mt-0.5 text-xs leading-4">
          <span
            key={state}
            className={changed ? "tick-in inline-block" : "inline-block"}
          >
            {busy
              ? t("integrations.clients.working")
              : t(`integrations.clients.state.${state}`)}
          </span>
          {client.transport === "stdio" && state !== "absent"
            ? ` · ${t("integrations.clients.bridge")}`
            : null}
        </p>
        {state !== "absent" && !sentence?.includes(client.displayPath) ? (
          <p
            className="font-data text-faint mt-0.5 text-[0.6875rem] leading-4 [overflow-wrap:anywhere]"
            title={client.configPath}
          >
            <PathText path={client.displayPath} />
          </p>
        ) : null}
        {NOTES.has(client.id) && state !== "absent" ? (
          <p className="text-muted mt-1 text-xs leading-4">
            {t(`integrations.clients.notes.${client.id}`)}
          </p>
        ) : null}
        {sentence ? (
          <p
            role="alert"
            className="text-ink mt-1.5 text-xs leading-relaxed [overflow-wrap:anywhere]"
          >
            <PathText path={sentence} />
          </p>
        ) : null}
      </div>
      {action}
    </div>
  );
}

/** The entry to paste by hand into a client that is not in the list. */
function OtherClient({
  mcpUrl,
  bridge,
  revealToken,
}: {
  mcpUrl: string;
  bridge: { command: string; args: string[] };
  revealToken: () => Promise<string | null>;
}) {
  const { t } = useTranslation();
  const [kind, setKind] = useState<"http" | "stdio">("http");
  const shown = manualEntry(kind, mcpUrl, MASK, bridge);

  const copy = async () => {
    try {
      const token = kind === "http" ? await revealToken() : "";
      if (token === null) return;
      await navigator.clipboard.writeText(
        manualEntry(kind, mcpUrl, token, bridge),
      );
      showSuccessToast(
        kind === "http"
          ? t("integrations.clients.other.copied")
          : t("integrations.clients.other.copiedBridge"),
      );
    } catch (failure) {
      showErrorToast(t("integrations.copyFailed"), messageOf(failure));
    }
  };

  return (
    <Group
      title={t("integrations.clients.other.title")}
      footer={
        kind === "http"
          ? t("integrations.clients.other.httpFooter")
          : t("integrations.clients.other.stdioFooter")
      }
    >
      <div className="p-3">
        <Segmented
          label={t("integrations.clients.other.label")}
          value={kind}
          options={[
            { value: "http", label: t("integrations.clients.other.http") },
            { value: "stdio", label: t("integrations.clients.other.stdio") },
          ]}
          onChange={(next) => setKind(next)}
          layoutId="integrations-other-kind"
        />
        <pre className="font-data bg-sunken text-ink mt-3 overflow-auto rounded-2xl p-3.5 text-[0.6875rem] leading-relaxed whitespace-pre-wrap [overflow-wrap:anywhere]">
          {shown}
        </pre>
        <div className="mt-3 flex justify-end">
          <Pill size="sm" tone="soft" onClick={() => void copy()}>
            <Copy className="size-4" />
            {t("integrations.clients.other.copy")}
          </Pill>
        </div>
      </div>
    </Group>
  );
}
