"use client";

import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { ConfirmSheet } from "@/components/connect/confirm-sheet";
import {
  takeConnectRequest,
  useConnectRequest,
} from "@/components/connect/requests";
import { useApi } from "@/components/connect/use-api";
import { Copy, Eye, Restart } from "@/components/icons";
import { IntegrationsEntry } from "@/components/integrations";
import {
  Group,
  Pill,
  RoundButton,
  Row,
  Screen,
  Switch,
} from "@/components/phone/screen";
import { RoutesEntry } from "@/components/routes/entry";
import { useShell } from "@/components/shell/shell-context";
import { formatClock } from "@/lib/format";
import { showErrorToast, showSuccessToast } from "@/lib/toast-utils";

const MASK = "••••••••••••";

/**
 * Connect: the local API and its MCP endpoint, for scripts and AI agents.
 * One line says what the server does now; one switch turns it on; the AI
 * clients group adds EmuFleet to the agents on this computer; the request
 * list shows each request as it arrives.
 */
export function ConnectScreen() {
  const { t } = useTranslation();
  const api = useApi();
  const [token, setToken] = useState<string | null>(null);
  const [port, setPort] = useState("");
  const [rotating, setRotating] = useState(false);
  const { push, tab } = useShell();
  const request = useConnectRequest();

  // A palette command asked for a screen of this tab.
  useEffect(() => {
    if (!request || tab !== "connect") return;
    takeConnectRequest(request.at);
    push(request.screen, request.params);
  }, [request, tab, push]);

  const status = api.status;
  const enabled = status?.enabled ?? false;
  const running = status?.running ?? false;
  const currentPort = status?.port ?? 47321;
  const url = status?.url ?? `http://127.0.0.1:${currentPort}`;
  const mcpUrl = status?.mcp_url ?? `${url}/mcp`;
  const portDraft = port === "" ? String(currentPort) : port;
  const portValid =
    /^\d+$/.test(portDraft) &&
    Number(portDraft) >= 1024 &&
    Number(portDraft) <= 65535;

  const secret = async (): Promise<string | null> =>
    token ?? (await api.revealToken());

  const copy = async (text: string, what: string) => {
    try {
      await navigator.clipboard.writeText(text);
      showSuccessToast(t("connect.copied", { what }));
    } catch (failure) {
      showErrorToast(t("connect.copyFailed"), String(failure));
    }
  };

  return (
    <Screen
      title={t("connect.title")}
      subtitle={
        running
          ? t("connect.subtitleOn", { url })
          : enabled
            ? t("connect.subtitleStarting")
            : t("connect.subtitleOff")
      }
    >
      <p
        className="text-muted px-5 pb-6 text-xs text-pretty"
        aria-live="polite"
      >
        {!running
          ? t(enabled ? "connect.state.starting" : "connect.state.off")
          : api.last
            ? t("connect.state.last", {
                count: status?.requests_served ?? 0,
                request: `${api.last.method} ${api.last.tool ?? api.last.path}`,
                status: api.last.status,
                time: formatClock(api.last.at),
              })
            : t("connect.state.on", { count: status?.requests_served ?? 0 })}
      </p>

      <RoutesEntry />

      <Group
        title={t("connect.server")}
        footer={status?.error ?? api.error ?? t("connect.serverFooter")}
      >
        <Row
          label={t("connect.enable")}
          description={
            running
              ? t("connect.listening", { port: currentPort })
              : t("connect.off")
          }
        >
          <Switch
            checked={enabled}
            disabled={api.busy || status === null}
            label={t("connect.enable")}
            onChange={(next) => void api.setEnabled(next)}
          />
        </Row>
        <Row
          label={t("connect.address")}
          description={<span className="font-data">{mcpUrl}</span>}
        >
          <RoundButton
            label={t("connect.copyAddress")}
            onClick={() => void copy(mcpUrl, t("connect.address"))}
          >
            <Copy className="size-[18px]" />
          </RoundButton>
        </Row>
        <Row label={t("connect.port")}>
          <input
            inputMode="numeric"
            aria-label={t("connect.port")}
            value={portDraft}
            onChange={(event) =>
              setPort(event.target.value.replace(/\D/g, "").slice(0, 5))
            }
            className="font-data bg-well text-ink h-9 w-20 rounded-md px-3 text-right text-sm outline-none focus:shadow-[inset_0_0_0_1.5px_var(--muted)]"
          />
          {portDraft !== String(currentPort) ? (
            <Pill
              size="sm"
              tone="solid"
              disabled={!portValid || api.busy}
              onClick={() =>
                void api.setPort(Number(portDraft)).then(() => setPort(""))
              }
            >
              {t("connect.save")}
            </Pill>
          ) : null}
        </Row>
        <Row
          label={t("connect.token")}
          detail={
            token ?? (status?.token_present ? MASK : t("connect.noToken"))
          }
        >
          <RoundButton
            label={token ? t("connect.hideToken") : t("connect.showToken")}
            disabled={!status?.token_present}
            onClick={() =>
              token ? setToken(null) : void api.revealToken().then(setToken)
            }
          >
            <Eye className="size-[18px]" />
          </RoundButton>
          <RoundButton
            label={t("connect.copyToken")}
            disabled={!status?.token_present}
            onClick={() =>
              void secret().then((value) => {
                if (value) void copy(value, t("connect.token"));
              })
            }
          >
            <Copy className="size-[18px]" />
          </RoundButton>
          <RoundButton
            label={t("connect.rotate")}
            disabled={!status?.token_present || api.busy}
            onClick={() => setRotating(true)}
          >
            <Restart className="size-[18px]" />
          </RoundButton>
        </Row>
      </Group>

      <Group
        title={t("connect.bridge.title")}
        footer={t("connect.bridge.footer")}
      >
        <Row
          label={t("connect.bridge.launch")}
          description={t("connect.bridge.launchBody")}
        >
          <Switch
            checked={status?.launch_from_bridge ?? false}
            disabled={api.busy || status === null}
            label={t("connect.bridge.launch")}
            onChange={(next) =>
              void api.setBridgeOptions({ launchFromBridge: next })
            }
          />
        </Row>
        <Row
          label={t("connect.bridge.all")}
          description={t("connect.bridge.allBody")}
        >
          <Switch
            checked={status?.clients_use_bridge ?? false}
            disabled={api.busy || status === null}
            label={t("connect.bridge.all")}
            onChange={(next) =>
              void api.setBridgeOptions({ clientsUseBridge: next })
            }
          />
        </Row>
      </Group>

      <ConfirmSheet
        open={rotating}
        title={t("connect.rotateConfirm.title")}
        body={t("connect.rotateConfirm.body")}
        action={t("connect.rotateConfirm.action")}
        busy={api.busy}
        onClose={() => setRotating(false)}
        onConfirm={() =>
          void api.rotateToken().then((value) => {
            setRotating(false);
            if (value) {
              setToken(value);
              showSuccessToast(t("connect.rotated"));
            }
          })
        }
      />

      <IntegrationsEntry />

      <Group
        title={t("connect.recent")}
        footer={
          api.requests.length === 0 ? t("connect.recentEmpty") : undefined
        }
      >
        {api.requests.length === 0 ? (
          <Row label={t("connect.noRequests")} />
        ) : (
          api.requests.map((row, index) => (
            <Row
              key={`${row.at}-${row.path}-${index}`}
              className={index === 0 ? "tick-in" : undefined}
              label={
                <span className="font-data text-sm">
                  {row.method} {row.tool ?? row.path}
                </span>
              }
              description={formatClock(row.at)}
              detail={`${row.status} · ${row.ms} ms`}
            />
          ))
        )}
      </Group>
    </Screen>
  );
}
