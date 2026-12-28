import { useEffect, useRef, useState } from "react";
import { Button, Checkbox, Spin } from "antd";
import { useTranslation } from "react-i18next";
import { applyOrganization, previewOrganization, undoOrganization } from "@/ipc";
import type { OrganizationOutcome, OrganizationPlan } from "@/ipc/types";
import { organizationExcludedIds, organizationGroupKey, organizationItemLabel } from "./settingsSearch";
import "./workspaces.css";

interface Props {
  disabled: boolean;
  revision: string;
}

/** Every mutation uses a backend-issued plan or receipt, never a frontend layout copy. */
export function OrganizationWorkspace({ disabled, revision }: Props) {
  const { t } = useTranslation();
  const [plan, setPlan] = useState<OrganizationPlan | null>(null);
  const [outcome, setOutcome] = useState<OrganizationOutcome | null>(null);
  const [confirmed, setConfirmed] = useState(false);
  const [includedGroups, setIncludedGroups] = useState<Set<string>>(new Set());
  const [busy, setBusy] = useState<"preview" | "apply" | "undo" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const running = useRef(false);
  const generation = useRef(0);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; generation.current++; };
  }, []);

  useEffect(() => {
    generation.current++;
    setPlan(null);
    setConfirmed(false);
    setIncludedGroups(new Set());
  }, [revision, disabled]);

  const run = async (kind: "preview" | "apply" | "undo") => {
    if (disabled || running.current || (kind === "apply" && (!plan || !confirmed)) ||
        (kind === "undo" && !outcome?.canUndo)) return;
    running.current = true;
    const request = generation.current;
    setBusy(kind);
    setError(null);
    setNotice(null);
    if (kind === "preview") { setPlan(null); setConfirmed(false); }
    try {
      if (kind === "preview") {
        const next = await previewOrganization();
        if (mounted.current && request === generation.current) {
          setPlan(next);
          setConfirmed(false);
          setIncludedGroups(new Set(next.groups.map(organizationGroupKey)));
        }
      } else if (kind === "apply" && plan) {
        const result = await applyOrganization(plan.id, organizationExcludedIds(plan.groups, includedGroups));
        if (mounted.current) {
          setOutcome(result);
          setPlan(null);
          setConfirmed(false);
        }
      } else if (kind === "undo" && outcome) {
        await undoOrganization(outcome.operationId);
        if (mounted.current) {
          setOutcome(null);
          setPlan(null);
          setNotice(t("settings.organizationUndone"));
        }
      }
    } catch (failure) {
      if (mounted.current) {
        setError(String(failure));
        if (kind === "apply") { setPlan(null); setConfirmed(false); }
      }
    } finally {
      running.current = false;
      if (mounted.current) setBusy(null);
    }
  };

  const itemList = (ids: string[]) => <details className="organization-items" open>
    <summary>{t("settings.organizationItems", { count: ids.length })}</summary>
    <ul>{ids.map((id) => <li key={id} title={id}>{organizationItemLabel(id)}</li>)}</ul>
  </details>;

  return <section id="setting-organization" tabIndex={-1} className="settings-card organization-workspace deskbox-workspace" aria-busy={busy !== null}>
    <div className="card-heading">{t("settings.organizationTitle")}</div>
    <div className="card-body">
      <p className="card-description">{t("settings.organizationHint")}</p>
      <div className="card-actions">
        <Button disabled={disabled || busy !== null} loading={busy === "preview"} onClick={() => void run("preview")}>
          {t(plan ? "settings.organizationRefresh" : "settings.organizationPreview")}
        </Button>
        {outcome?.canUndo && <Button disabled={disabled || busy !== null} loading={busy === "undo"} onClick={() => void run("undo")}>
          {t("settings.organizationUndo")}
        </Button>}
      </div>
      {busy && <div className="organization-status" role="status" aria-live="polite"><Spin size="small" />{t("settings.organizationBusy." + busy)}</div>}
      {error && <div className="feature-note is-error" role="alert"><span>{error}<br />{t("settings.organizationConflictHint")}</span></div>}
      {notice && <p className="organization-status" role="status">{notice}</p>}
      {outcome && <div className="organization-result" role="status">
        <strong>{t("settings.organizationDone")}</strong>
        <p>{t("settings.organizationResult", { count: outcome.assigned, groups: outcome.groups })}</p>
        {outcome.canUndo && <small>{t("settings.organizationUndoHint")}</small>}
      </div>}
      {plan && <>
        <p className="card-description">{t("settings.organizationSelectionHint")}</p>
        <div className="workspace-columns">
        <div className="organization-groups workspace-targets">
          {plan.groups.map((group) => <article key={organizationGroupKey(group)} className={"organization-group workspace-target-card" + (!includedGroups.has(organizationGroupKey(group)) ? " is-excluded" : "")}>
            <div className="workspace-target-heading">
            <Checkbox disabled={disabled || busy !== null} checked={includedGroups.has(organizationGroupKey(group))} aria-label={t("settings.organizationIncludeGroup", { title: group.title })} onChange={(event) => {
              const included = event.target.checked;
              setIncludedGroups((current) => { const next = new Set(current); if (included) next.add(organizationGroupKey(group)); else next.delete(organizationGroupKey(group)); return next; });
              setConfirmed(false);
            }}><strong title={group.title}>{group.title}</strong></Checkbox>
            <small>{group.itemIds.length}</small>
            </div>
            <small className="workspace-monitor" title={group.monitor}>{t("settings.organizationMonitor")}: {group.monitor}</small>
            {itemList(group.itemIds)}
          </article>)}
        </div>
        <aside className="workspace-retained" aria-label={t("settings.organizationStay")}>
          <div className="workspace-target-heading"><strong>{t("settings.organizationStay")}</strong><small>{plan.unassigned.length}</small></div>
          {itemList(plan.unassigned)}
        </aside>
        </div>
        {plan.changes === 0 && <p role="status">{t("settings.organizationNoChanges")}</p>}
        <div className="workspace-footer">
        <p className="organization-summary" role="status">{t("settings.organizationSummary", { total: plan.total, changes: plan.changes })}</p>
        <div className="organization-confirm">
          <Checkbox disabled={disabled || busy !== null || plan.changes === 0} checked={confirmed} onChange={(event) => setConfirmed(event.target.checked)}>{t("settings.organizationConfirm")}</Checkbox>
          <Button type="primary" disabled={disabled || busy !== null || !confirmed || plan.changes === 0} loading={busy === "apply"} onClick={() => void run("apply")}>{t("settings.organizationApply")}</Button>
        </div>
        </div>
      </>}
    </div>
  </section>;
}
