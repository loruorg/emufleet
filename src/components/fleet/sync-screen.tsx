"use client";

import { useTranslation } from "react-i18next";

import {
  deleteSyncGroup,
  setSyncEnabled,
  useSyncGroups,
} from "@/components/fleet/sync-store";
import { Group, Row, Screen, Switch } from "@/components/phone/screen";
import { StatusDot } from "@/components/phone/status-dot";
import { askConfirm } from "@/components/shell/confirm";
import { useDevices } from "@/hooks/use-devices";
import { messageOf } from "@/hooks/use-fleet";
import { showErrorToast } from "@/lib/toast-utils";
import { groupMembers, type SyncGroup } from "@/types/stream";

/**
 * The sync groups: for each one, the leader and the devices that copy it.
 * A switch turns the whole group on or off; a switch on a member pauses only
 * that device and keeps it in the group.
 */
export function SyncGroupsScreen() {
  const { t } = useTranslation();
  const groups = useSyncGroups();

  return (
    <Screen title={t("fleet.syncGroups")} subtitle={t("fleet.syncNote")}>
      {groups.length === 0 ? (
        <p className="text-muted px-5 text-sm text-pretty">
          {t("fleet.sync.empty")}
        </p>
      ) : (
        groups.map((group) => <GroupCard key={group.id} group={group} />)
      )}
    </Screen>
  );
}

function GroupCard({ group }: { group: SyncGroup }) {
  const { t } = useTranslation();
  const devices = useDevices();
  const byId = new Map(devices.map((device) => [device.id, device]));

  const change = (run: () => Promise<void>) =>
    void run().catch((failure) =>
      showErrorToast(t("fleet.sync.failed"), messageOf(failure)),
    );

  const remove = async () => {
    const confirmed = await askConfirm({
      title: t("fleet.sync.deleteTitle", { name: group.name }),
      body: t("fleet.sync.deleteBody"),
      action: t("fleet.sync.delete"),
      destructive: true,
    });
    if (confirmed) change(() => deleteSyncGroup(group.id));
  };

  return (
    <Group title={group.name} footer={t("fleet.sync.liftNote")}>
      <Row label={t("fleet.sync.running")}>
        <Switch
          checked={group.enabled}
          label={t("fleet.sync.running")}
          onChange={(next) => change(() => setSyncEnabled(group.id, next))}
        />
      </Row>
      {groupMembers(group).map((id) => {
        const device = byId.get(id);
        const leader = id === group.leaderId;
        const receiving = !group.pausedIds.includes(id);
        return (
          <Row
            key={id}
            icon={device ? <StatusDot status={device.status} /> : null}
            label={device?.display_name ?? id}
            description={
              leader ? t("fleet.sync.leader") : t("fleet.sync.follower")
            }
          >
            {leader ? null : (
              <Switch
                checked={receiving}
                disabled={!group.enabled}
                label={t("fleet.sync.receiving")}
                onChange={(next) =>
                  change(() => setSyncEnabled(group.id, next, id))
                }
              />
            )}
          </Row>
        );
      })}
      <button
        type="button"
        data-pressable
        data-destructive=""
        onClick={() => void remove()}
        className="group-row text-ink flex min-h-12 w-full items-center justify-center px-4 text-base"
      >
        {t("fleet.sync.delete")}
      </button>
    </Group>
  );
}
