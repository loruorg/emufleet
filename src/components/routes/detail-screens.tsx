"use client";

import { useState } from "react";
import { useTranslation } from "react-i18next";

import { Group, Pill, Row, Screen } from "@/components/phone/screen";
import { CoreCard } from "@/components/routes/core-card";
import {
  CheckPanel,
  DeleteGroup,
  HistoryGroup,
  UsersGroup,
} from "@/components/routes/detail-parts";
import {
  hostPort,
  PROTOCOL_NAME,
  parseTags,
  ROUTES,
} from "@/components/routes/model";
import {
  needsCore,
  reloadLibrary,
  updateRoute,
  useEgress,
} from "@/components/routes/store";
import {
  FactRow,
  Failed,
  SettingRow,
  Waiting,
} from "@/components/settings/primitives";
import { useShell } from "@/components/shell/shell-context";
import { Input } from "@/components/ui/input";
import { messageOf } from "@/hooks/use-fleet";
import { NO_VALUE } from "@/lib/format";
import { showSuccessToast } from "@/lib/toast-utils";
import type { VpnEntry } from "@/types/egress";

/** The library is not read yet, or the route is gone. */
function Missing({ kind }: { kind: "proxy" | "vpn" }) {
  const { t } = useTranslation();
  const egress = useEgress();
  return (
    <Screen title={t(`routes.detail.${kind}`)} compact>
      <div className="px-5 pt-3 pb-6">
        {!egress.library ? (
          egress.error ? (
            <Failed
              title={t("routes.list.unread")}
              detail={egress.error}
              action={t("routes.common.retry")}
              onAction={() => void reloadLibrary()}
            />
          ) : (
            <Waiting>{t("routes.list.reading")}</Waiting>
          )
        ) : (
          <p className="text-muted text-sm">
            {t(`routes.detail.gone.${kind}`)}
          </p>
        )}
      </div>
    </Screen>
  );
}

/**
 * One proxy: its path with the check, the check history, its fields (a
 * secret shows only as "saved"), the devices that use it, and delete.
 */
export function ProxyScreen({ id }: { id: string }) {
  const { t } = useTranslation();
  const { push } = useShell();
  const egress = useEgress();
  const proxy = egress.library?.proxies.find((entry) => entry.id === id);
  if (!proxy) return <Missing kind="proxy" />;

  const edit = () => push(ROUTES.add, { id: proxy.id });

  return (
    <Screen
      title={proxy.name}
      subtitle={
        <span className="font-data text-xs">
          {`${PROTOCOL_NAME[proxy.protocol]} · ${hostPort(proxy.host, proxy.port)}`}
        </span>
      }
      actions={
        <Pill size="sm" tone="ghost" onClick={edit}>
          {t("routes.detail.edit")}
        </Pill>
      }
    >
      {needsCore(proxy.protocol) ? <CoreCard /> : null}
      <CheckPanel route={proxy} />
      <HistoryGroup id={proxy.id} />

      <Group title={t("routes.detail.fields")}>
        <FactRow
          label={t("routes.field.protocol")}
          value={PROTOCOL_NAME[proxy.protocol]}
        />
        <FactRow label={t("routes.field.host")} value={proxy.host} />
        <FactRow label={t("routes.field.port")} value={String(proxy.port)} />
        <FactRow
          label={t("routes.field.username")}
          value={proxy.username ?? t("routes.detail.none")}
        />
        <FactRow
          label={t(
            needsCore(proxy.protocol)
              ? "routes.field.key"
              : "routes.field.password",
          )}
          value={
            proxy.hasSecret ? t("routes.detail.saved") : t("routes.detail.none")
          }
          tone={proxy.hasSecret ? "var(--ink)" : undefined}
        />
        {proxy.detail ? (
          <FactRow
            label={t(
              proxy.protocol === "shadowsocks"
                ? "routes.field.cipher"
                : "routes.field.transport",
            )}
            value={proxy.detail}
          />
        ) : null}
        <FactRow
          label={t("routes.field.tags")}
          value={proxy.tags.length > 0 ? proxy.tags.join(", ") : NO_VALUE}
        />
        <Row label={t("routes.detail.editRow")} onPress={edit} />
      </Group>

      <UsersGroup route={proxy} kind="proxy" />
      <DeleteGroup route={proxy} label={t("routes.detail.deleteProxy")} />
    </Screen>
  );
}

/**
 * One WireGuard VPN: its path with the check, the history, the tunnel
 * (endpoint, addresses, DNS), its name and tags, devices, and delete.
 */
export function VpnScreen({ id }: { id: string }) {
  const { t } = useTranslation();
  const egress = useEgress();
  const vpn = egress.library?.vpns.find((entry) => entry.id === id);
  if (!vpn) return <Missing kind="vpn" />;

  return (
    <Screen
      title={vpn.name}
      subtitle={
        <span className="font-data text-xs">
          {`${PROTOCOL_NAME[vpn.protocol]} · ${vpn.endpoint}`}
        </span>
      }
    >
      <CheckPanel route={vpn} />
      <HistoryGroup id={vpn.id} />

      <Group title={t("routes.detail.tunnel")}>
        <FactRow
          label={t("routes.field.endpoint")}
          value={vpn.endpoint}
          stacked
        />
        <FactRow
          label={t("routes.field.addresses")}
          value={vpn.addresses.length > 0 ? vpn.addresses.join(", ") : NO_VALUE}
          stacked
        />
        <FactRow
          label={t("routes.field.dns")}
          value={
            vpn.dns.length > 0 ? vpn.dns.join(", ") : t("routes.detail.none")
          }
          stacked
        />
        <FactRow
          label={t("routes.field.key")}
          value={t("routes.detail.saved")}
          tone="var(--ink)"
        />
      </Group>

      <NameTags key={`${vpn.name}|${vpn.tags.join(",")}`} vpn={vpn} />
      <UsersGroup route={vpn} kind="vpn" />
      <DeleteGroup route={vpn} label={t("routes.detail.deleteVpn")} />
    </Screen>
  );
}

/** A VPN's name and tags. The save button shows once something changed. */
function NameTags({ vpn }: { vpn: VpnEntry }) {
  const { t } = useTranslation();
  const [name, setName] = useState(vpn.name);
  const [tags, setTags] = useState(vpn.tags.join(", "));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const changed =
    name.trim() !== vpn.name ||
    parseTags(tags).join(",") !== vpn.tags.join(",");

  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      await updateRoute(vpn.id, {
        name: name.trim(),
        tags: parseTags(tags),
      });
      showSuccessToast(t("routes.form.saved"));
    } catch (failure) {
      setError(messageOf(failure));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Group title={t("routes.detail.nameTags")}>
      <form
        className="contents"
        onSubmit={(event) => {
          event.preventDefault();
          if (changed && name.trim() && !busy) void save();
        }}
      >
        <SettingRow label={t("routes.field.name")}>
          <Input
            value={name}
            aria-label={t("routes.field.name")}
            aria-invalid={name.trim() ? undefined : true}
            onChange={(event) => setName(event.target.value)}
          />
        </SettingRow>
        <SettingRow
          label={t("routes.field.tags")}
          note={
            <p className="text-muted text-xs">{t("routes.form.tagsNote")}</p>
          }
        >
          <Input
            value={tags}
            aria-label={t("routes.field.tags")}
            placeholder={t("routes.form.tagsPlaceholder")}
            onChange={(event) => setTags(event.target.value)}
          />
        </SettingRow>
        {error ? (
          <div className="group-row px-4 py-3">
            <Failed title={t("routes.form.notSaved")} detail={error} />
          </div>
        ) : null}
        {changed ? (
          <div className="group-row flex justify-end px-4 py-3">
            <Pill
              type="submit"
              size="sm"
              disabled={busy || !name.trim()}
              aria-busy={busy || undefined}
            >
              {t("routes.form.save")}
            </Pill>
          </div>
        ) : null}
      </form>
    </Group>
  );
}
