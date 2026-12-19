"use client";

import { useEffect, useId, useState } from "react";
import { useTranslation } from "react-i18next";

import { Group, Pill, Screen } from "@/components/phone/screen";
import { CheckMark } from "@/components/routes/marks";
import {
  FIELD_PROTOCOLS,
  PROTOCOL_NAME,
  PROXY_PROTOCOLS,
  parseTags,
  ROUTES,
  SS_CIPHERS,
} from "@/components/routes/model";
import {
  findRoute,
  importPreview,
  needsCore,
  saveProxy,
  updateRoute,
  useEgress,
} from "@/components/routes/store";
import {
  Failed,
  Note,
  QuietAction,
  Segmented,
  SettingRow,
} from "@/components/settings/primitives";
import { useShell } from "@/components/shell/shell-context";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Sweep } from "@/components/ui/states";
import { messageOf } from "@/hooks/use-fleet";
import { cn } from "@/lib/utils";
import type {
  ImportItem,
  ProxyEntry,
  ProxyInput,
  ProxyProtocol,
} from "@/types/egress";

type Mode = "fields" | "paste";

interface Draft {
  name: string;
  protocol: ProxyProtocol;
  host: string;
  port: string;
  username: string;
  password: string;
  cipher: string;
  tags: string;
  link: string;
}

function draftOf(proxy: ProxyEntry | null): Draft {
  return {
    name: proxy?.name ?? "",
    protocol: proxy?.protocol ?? "http",
    host: proxy?.host ?? "",
    port: proxy ? String(proxy.port) : "",
    username: proxy?.username ?? "",
    password: "",
    cipher: proxy?.protocol === "shadowsocks" ? (proxy.detail ?? "") : "",
    tags: proxy?.tags.join(", ") ?? "",
    link: "",
  };
}

export const TEXTAREA = cn(
  "bg-sunken text-ink placeholder:text-muted font-data block w-full resize-y rounded-md px-3.5 py-3 text-sm leading-relaxed outline-none",
  "focus:shadow-[inset_0_0_0_1.5px_var(--muted)]",
  "aria-invalid:shadow-[inset_0_0_0_1.5px_var(--error-ink)]",
);

/**
 * Add a proxy, or edit one. Two ways in: the fields, for HTTP, HTTPS, SOCKS
 * and Shadowsocks; or one pasted line or link, for any protocol. A stored
 * password never comes back to the form: it shows as saved, and an empty
 * field keeps it.
 */
export function ProxyFormScreen({
  id,
  back = false,
}: {
  id?: string;
  /** Return to the screen that asked, not to the new proxy. */
  back?: boolean;
}) {
  const { t } = useTranslation();
  const { pop, push } = useShell();
  const egress = useEgress();
  const found = id ? findRoute(egress.library, id) : null;
  const editing = found?.kind === "proxy" ? found : null;
  const [mode, setMode] = useState<Mode>("fields");
  const [draft, setDraft] = useState<Draft>(() => draftOf(editing));
  const [loadedFor, setLoadedFor] = useState<string | null>(
    editing?.id ?? null,
  );
  const [clearSecret, setClearSecret] = useState(false);
  const [tried, setTried] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const ciphers = useId();

  // The library can arrive after the screen: fill the form once it does.
  useEffect(() => {
    if (editing && loadedFor !== editing.id) {
      setDraft(draftOf(editing));
      setLoadedFor(editing.id);
    }
  }, [editing, loadedFor]);

  const patch = (next: Partial<Draft>) =>
    setDraft((prev) => ({ ...prev, ...next }));

  const coreProtocol = needsCore(draft.protocol);
  const linkMode = mode === "paste" || coreProtocol;
  // Editing a VLESS, VMess or Trojan proxy: a new link replaces it, an empty
  // one keeps it.
  const keepLink = Boolean(
    editing && needsCore(editing.protocol) && coreProtocol && mode === "fields",
  );
  const preview = useLinkPreview(draft.link, linkMode);

  const port = Number(draft.port);
  const problems = {
    host: !linkMode && !draft.host.trim(),
    port:
      !linkMode &&
      (!/^\d+$/.test(draft.port.trim()) || port < 1 || port > 65535),
    cipher:
      !linkMode && draft.protocol === "shadowsocks" && !draft.cipher.trim(),
    password:
      !linkMode &&
      draft.protocol === "shadowsocks" &&
      !draft.password &&
      (!editing?.hasSecret || clearSecret),
    link: linkMode && !keepLink && !draft.link.trim(),
    many: linkMode && (preview?.count ?? 0) > 1,
    unreadable:
      linkMode &&
      Boolean(draft.link.trim()) &&
      (preview?.error !== null && preview?.error !== undefined
        ? true
        : preview?.item?.ok === false),
  };
  const invalid = Object.values(problems).some(Boolean);

  const save = async () => {
    setTried(true);
    if (invalid || busy) return;
    setBusy(true);
    setError(null);
    const name = draft.name.trim() || undefined;
    const tags = parseTags(draft.tags);
    try {
      let saved: { id: string };
      if (keepLink && !draft.link.trim() && editing) {
        saved = await updateRoute(editing.id, {
          name: name ?? editing.name,
          tags,
        });
      } else {
        const input: ProxyInput = linkMode
          ? { id: editing?.id, name, tags, link: draft.link.trim() }
          : {
              id: editing?.id,
              name,
              tags,
              protocol: draft.protocol,
              host: draft.host.trim(),
              port,
              username: draft.username.trim() || null,
              password:
                draft.protocol === "socks4"
                  ? undefined
                  : draft.password
                    ? draft.password
                    : editing
                      ? clearSecret
                        ? null
                        : undefined
                      : undefined,
              cipher:
                draft.protocol === "shadowsocks"
                  ? draft.cipher.trim()
                  : undefined,
            };
        saved = await saveProxy(input);
      }
      if (editing || back) {
        pop();
      } else {
        pop();
        push(ROUTES.proxy, { id: saved.id });
      }
    } catch (failure) {
      setError(messageOf(failure));
    } finally {
      setBusy(false);
    }
  };

  const title = editing ? t("routes.form.editTitle") : t("routes.form.title");

  return (
    <Screen
      title={title}
      subtitle={editing ? editing.name : t("routes.form.subtitle")}
    >
      <form
        onSubmit={(event) => {
          event.preventDefault();
          void save();
        }}
      >
        {editing ? null : (
          <div className="px-4 pb-4">
            <Segmented<Mode>
              label={t("routes.form.mode")}
              value={mode}
              options={[
                { value: "fields", label: t("routes.form.fields") },
                { value: "paste", label: t("routes.form.paste") },
              ]}
              onChange={(next) => setMode(next)}
              layoutId="routes-form-mode"
            />
          </div>
        )}

        {mode === "fields" ? (
          <Group
            title={t("routes.form.connection")}
            footer={coreProtocol ? t("routes.form.coreNote") : undefined}
          >
            <SettingRow label={t("routes.field.protocol")}>
              <Select
                value={draft.protocol}
                onValueChange={(value) =>
                  patch({ protocol: value as ProxyProtocol })
                }
              >
                <SelectTrigger aria-label={t("routes.field.protocol")}>
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {PROXY_PROTOCOLS.map((value) => (
                    <SelectItem key={value} value={value}>
                      {PROTOCOL_NAME[value]}
                      {FIELD_PROTOCOLS.includes(value)
                        ? ""
                        : ` · ${t("routes.form.asLink")}`}
                      {needsCore(value) && !egress.core?.installed
                        ? ` · ${t("routes.form.needsCore")}`
                        : ""}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </SettingRow>

            {coreProtocol ? (
              <LinkField
                value={draft.link}
                onChange={(link) => patch({ link })}
                invalid={tried && problems.link}
                preview={preview}
                optional={keepLink}
              />
            ) : (
              <>
                <SettingRow
                  label={t("routes.form.address")}
                  note={
                    tried && (problems.host || problems.port) ? (
                      <Note tone="error">
                        {problems.host
                          ? t("routes.form.needHost")
                          : t("routes.form.needPort")}
                      </Note>
                    ) : null
                  }
                >
                  <div className="flex gap-2">
                    <Input
                      value={draft.host}
                      aria-label={t("routes.field.host")}
                      aria-invalid={tried && problems.host ? true : undefined}
                      placeholder="proxy.example.com"
                      autoComplete="off"
                      spellCheck={false}
                      className="font-data min-w-0 flex-1 text-sm"
                      onChange={(event) => patch({ host: event.target.value })}
                    />
                    <Input
                      value={draft.port}
                      inputMode="numeric"
                      aria-label={t("routes.field.port")}
                      aria-invalid={tried && problems.port ? true : undefined}
                      placeholder="8080"
                      className="font-data w-24 shrink-0 text-sm"
                      onChange={(event) =>
                        patch({
                          port: event.target.value
                            .replace(/\D/g, "")
                            .slice(0, 5),
                        })
                      }
                    />
                  </div>
                </SettingRow>
                {draft.protocol === "shadowsocks" ? (
                  <SettingRow
                    label={t("routes.field.cipher")}
                    note={
                      tried && problems.cipher ? (
                        <Note tone="error">{t("routes.form.needCipher")}</Note>
                      ) : null
                    }
                  >
                    <Input
                      value={draft.cipher}
                      list={ciphers}
                      aria-label={t("routes.field.cipher")}
                      aria-invalid={tried && problems.cipher ? true : undefined}
                      placeholder={SS_CIPHERS[0]}
                      autoComplete="off"
                      spellCheck={false}
                      className="font-data text-sm"
                      onChange={(event) =>
                        patch({ cipher: event.target.value })
                      }
                    />
                    <datalist id={ciphers}>
                      {SS_CIPHERS.map((cipher) => (
                        <option key={cipher} value={cipher} />
                      ))}
                    </datalist>
                  </SettingRow>
                ) : (
                  <SettingRow
                    label={t("routes.field.username")}
                    value={t("routes.form.optional")}
                  >
                    <Input
                      value={draft.username}
                      aria-label={t("routes.field.username")}
                      autoComplete="off"
                      spellCheck={false}
                      className="font-data text-sm"
                      onChange={(event) =>
                        patch({ username: event.target.value })
                      }
                    />
                  </SettingRow>
                )}
                {draft.protocol === "socks4" ? null : (
                  <SettingRow
                    label={t("routes.field.password")}
                    value={
                      editing?.hasSecret && !clearSecret
                        ? t("routes.detail.saved")
                        : draft.protocol === "shadowsocks"
                          ? undefined
                          : t("routes.form.optional")
                    }
                    note={
                      tried && problems.password ? (
                        <Note tone="error">
                          {t("routes.form.needPassword")}
                        </Note>
                      ) : editing?.hasSecret ? (
                        <div className="flex items-center justify-between gap-2">
                          <Note>
                            {clearSecret
                              ? t("routes.form.secretCleared")
                              : t("routes.form.secretKept")}
                          </Note>
                          <QuietAction
                            onClick={() => {
                              setClearSecret(!clearSecret);
                              patch({ password: "" });
                            }}
                          >
                            {clearSecret
                              ? t("routes.form.keepSecret")
                              : t("routes.form.clearSecret")}
                          </QuietAction>
                        </div>
                      ) : null
                    }
                  >
                    <Input
                      type="password"
                      value={draft.password}
                      aria-label={t("routes.field.password")}
                      aria-invalid={
                        tried && problems.password ? true : undefined
                      }
                      placeholder={
                        editing?.hasSecret && !clearSecret
                          ? t("routes.form.secretPlaceholder")
                          : undefined
                      }
                      autoComplete="new-password"
                      className="font-data text-sm"
                      onChange={(event) => {
                        patch({ password: event.target.value });
                        if (event.target.value) setClearSecret(false);
                      }}
                    />
                  </SettingRow>
                )}
              </>
            )}
          </Group>
        ) : (
          <Group
            title={t("routes.form.paste")}
            footer={t("routes.form.pasteFooter")}
          >
            <LinkField
              value={draft.link}
              onChange={(link) => patch({ link })}
              invalid={tried && problems.link}
              preview={preview}
            />
          </Group>
        )}

        <Group title={t("routes.form.nameTags")}>
          <SettingRow
            label={t("routes.field.name")}
            value={editing ? undefined : t("routes.form.optional")}
          >
            <Input
              value={draft.name}
              aria-label={t("routes.field.name")}
              placeholder={t("routes.form.namePlaceholder")}
              onChange={(event) => patch({ name: event.target.value })}
            />
          </SettingRow>
          <SettingRow
            label={t("routes.field.tags")}
            note={<Note>{t("routes.form.tagsNote")}</Note>}
          >
            <Input
              value={draft.tags}
              aria-label={t("routes.field.tags")}
              placeholder={t("routes.form.tagsPlaceholder")}
              onChange={(event) => patch({ tags: event.target.value })}
            />
          </SettingRow>
        </Group>

        {error ? (
          <div className="px-5 pb-4">
            <Failed title={t("routes.form.notSaved")} detail={error} />
          </div>
        ) : null}

        <div className="px-4 pb-6">
          <Pill
            type="submit"
            tone="solid"
            size="lg"
            className="w-full"
            disabled={busy}
            aria-busy={busy || undefined}
          >
            {busy
              ? t("routes.form.saving")
              : editing
                ? t("routes.form.save")
                : t("routes.form.add")}
          </Pill>
          {tried && invalid && !busy ? (
            <p className="text-muted mt-2 text-center text-xs" role="alert">
              {problems.many
                ? t("routes.form.oneOnly")
                : t("routes.form.fixFields")}
            </p>
          ) : null}
        </div>
      </form>
    </Screen>
  );
}

interface LinkPreview {
  item: ImportItem | null;
  count: number;
  error: string | null;
}

/** Parse the pasted line on the backend as it is typed, without saving it. */
function useLinkPreview(link: string, enabled: boolean): LinkPreview | null {
  const [state, setState] = useState<(LinkPreview & { text: string }) | null>(
    null,
  );
  const text = link.trim();

  useEffect(() => {
    if (!enabled || !text) {
      setState(null);
      return;
    }
    let live = true;
    const timer = window.setTimeout(() => {
      importPreview(text, undefined)
        .then((preview) => {
          if (!live) return;
          setState({
            text,
            item: preview.items[0] ?? null,
            count: preview.items.length,
            error: null,
          });
        })
        .catch((failure: unknown) => {
          if (live) {
            setState({ text, item: null, count: 0, error: messageOf(failure) });
          }
        });
    }, 300);
    return () => {
      live = false;
      window.clearTimeout(timer);
    };
  }, [text, enabled]);

  return state && state.text === text ? state : null;
}

/** One pasted line or share link, and what the backend reads in it. */
function LinkField({
  value,
  onChange,
  invalid,
  preview,
  optional = false,
}: {
  value: string;
  onChange: (value: string) => void;
  invalid: boolean;
  preview: LinkPreview | null;
  /** Editing: an empty field keeps the saved link. */
  optional?: boolean;
}) {
  const { t } = useTranslation();
  const { push } = useShell();
  const egress = useEgress();
  const field = useId();
  const item = preview?.item ?? null;
  const duplicate = item?.duplicateOf
    ? findRoute(egress.library, item.duplicateOf)
    : null;

  return (
    <SettingRow
      label={<label htmlFor={field}>{t("routes.form.link")}</label>}
      note={
        <div aria-live="polite" className="flex min-h-5 flex-col gap-1.5">
          {!value.trim() ? (
            <Note>
              {optional ? t("routes.form.linkKeep") : t("routes.form.linkNote")}
            </Note>
          ) : !preview ? (
            <span className="flex items-center gap-2">
              <Sweep width={40} />
              <span className="text-muted text-xs">
                {t("routes.form.reading")}
              </span>
            </span>
          ) : preview.error ? (
            <Note tone="error">{preview.error}</Note>
          ) : !item ? (
            <Note tone="error">{t("routes.form.nothingFound")}</Note>
          ) : (
            <div className="tick-in flex items-start gap-2">
              <span className="text-ink mt-0.5">
                <CheckMark form={item.ok ? "ok" : "failed"} size={12} />
              </span>
              <div className="flex min-w-0 flex-col gap-0.5">
                {item.ok ? (
                  <p className="font-data text-ink text-xs break-all">
                    {[
                      item.protocol ? PROTOCOL_NAME[item.protocol] : null,
                      item.address,
                      item.name,
                    ]
                      .filter(Boolean)
                      .join(" · ")}
                  </p>
                ) : (
                  <p className="text-xs" style={{ color: "var(--error-ink)" }}>
                    {item.error ?? t("routes.form.nothingFound")}
                  </p>
                )}
                {preview.count > 1 ? (
                  <p className="text-muted text-xs">
                    {t("routes.form.many", { count: preview.count })}
                  </p>
                ) : null}
                {duplicate ? (
                  <p className="text-muted text-xs">
                    {t("routes.form.duplicate", { name: duplicate.name })}{" "}
                    <button
                      type="button"
                      className="text-ink underline underline-offset-2"
                      onClick={() =>
                        push(
                          duplicate.kind === "proxy"
                            ? ROUTES.proxy
                            : ROUTES.vpn,
                          { id: duplicate.id },
                        )
                      }
                    >
                      {t("routes.form.openDuplicate")}
                    </button>
                  </p>
                ) : null}
              </div>
            </div>
          )}
        </div>
      }
    >
      <textarea
        id={field}
        value={value}
        rows={3}
        aria-invalid={invalid || undefined}
        placeholder={t("routes.form.linkPlaceholder")}
        autoComplete="off"
        spellCheck={false}
        className={TEXTAREA}
        onChange={(event) => onChange(event.target.value)}
      />
    </SettingRow>
  );
}
