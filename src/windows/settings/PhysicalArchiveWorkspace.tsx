import {useEffect,useRef,useState} from "react";
import {Button,Checkbox,Progress} from "antd";
import {useTranslation} from "react-i18next";
import {archiveHistory,chooseArchiveFolder,executeArchive,onArchiveProgress,previewArchive,recoverArchive,undoArchive,launchItem} from "@/ipc";
import type {ArchiveHistoryEntry,ArchivePlan,ArchiveProgress} from "@/ipc/types";
import {archiveSelection,archiveExclusions,canExecuteArchive} from "./archiveModel";
import "./workspaces.css";

/** 物理操作仅提交后端预览 ID；选择变化必须重新确认。 */
export function PhysicalArchiveWorkspace({disabled}:{disabled:boolean}) {
  const {t}=useTranslation();
  const [root,setRoot]=useState("");const [plan,setPlan]=useState<ArchivePlan|null>(null);
  const [history,setHistory]=useState<ArchiveHistoryEntry[]>([]);const [excluded,setExcluded]=useState<Set<string>>(new Set());
  const [confirmed,setConfirmed]=useState(false);const [busy,setBusy]=useState<string|null>(null);
  const [error,setError]=useState<string|null>(null);const [progress,setProgress]=useState<ArchiveProgress|null>(null);
  const mounted=useRef(false);const running=useRef(false);const generation=useRef(0);
  useEffect(()=>{mounted.current=true;let unlisten:(()=>void)|undefined;
    if(!disabled){void archiveHistory().then(next=>{if(mounted.current)setHistory(next);}).catch(e=>{if(mounted.current)setError(String(e));});
      void onArchiveProgress(next=>{if(mounted.current&&running.current)setProgress(next);}).then(off=>{if(mounted.current)unlisten=off;else off();}).catch(()=>{});}
    return()=>{mounted.current=false;unlisten?.();generation.current++;};},[disabled]);
  async function run(kind:"choose"|"preview"|"execute"|"undo"|"recover"|"history",id?:string){
    if(disabled||running.current||(kind==="execute"&&!canExecuteArchive(plan,excluded,confirmed,running.current,disabled)))return;
    running.current=true;const request=generation.current;setBusy(kind);setError(null);setProgress(null);
    try{
      if(kind==="choose"){const chosen=await chooseArchiveFolder();if(mounted.current&&request===generation.current&&chosen){setRoot(chosen);setPlan(null);setExcluded(new Set());setConfirmed(false);}}
      if(kind==="preview"){setPlan(null);setConfirmed(false);const next=await previewArchive(root.trim());if(mounted.current&&request===generation.current){setPlan(next);setExcluded(new Set());}}
      if(kind==="execute"&&plan){await executeArchive(plan.id,archiveExclusions(plan,excluded));if(mounted.current){setPlan(null);setConfirmed(false);}}
      if(kind==="undo"&&id)await undoArchive(id);
      if(kind==="recover"&&id)await recoverArchive(id);
      if(kind!=="choose"&&kind!=="preview"){const next=await archiveHistory();if(mounted.current)setHistory(next);}
    }catch(failure){if(mounted.current){setError(String(failure));if(kind==="execute"){setPlan(null);setConfirmed(false);}try{setHistory(await archiveHistory());}catch{/* 已有进度保留到操作结束后刷新。 */}}}
    finally{running.current=false;if(mounted.current)setBusy(null);}
  }
  const selected=archiveSelection(plan,excluded);
  return <section className="settings-card physical-archive deskbox-workspace" id="setting-physical-archive" tabIndex={-1} aria-busy={busy!==null}>
    <div className="card-heading">{t("settings.archive.title")}</div>
    <div className="card-body">
      <p className="card-description">{t("settings.archive.hint")}</p>
      <div className="feature-note"><span>{t("settings.archive.boundary")}</span></div>
      <label className="archive-root">{t("settings.archive.folder")}
        <input value={root} placeholder={t("settings.archive.folderPlaceholder")} disabled={disabled||busy!==null}
          onChange={e=>{setRoot(e.target.value);setPlan(null);setConfirmed(false);}} />
      </label>
      <div className="card-actions">
        <Button disabled={disabled||busy!==null} loading={busy==="choose"} onClick={()=>void run("choose")}>{t("settings.archive.choose")}</Button>
        <Button disabled={disabled||busy!==null||!root.trim()} loading={busy==="preview"} onClick={()=>void run("preview")}>{t("settings.archive.preview")}</Button>
        <Button disabled={disabled||busy!==null} onClick={()=>void run("history")}>{t("settings.archive.refreshHistory")}</Button>
        <Button disabled={disabled||busy!==null||!root.trim()} onClick={()=>void launchItem(root.trim()).catch(e=>setError(String(e)))}>{t("settings.archive.openFolder")}</Button>
      </div>
      {busy&&<div role="status" aria-live="polite">{t("settings.archive.working")}</div>}
      {progress&&<div role="status"><Progress percent={progress.total?Math.round(progress.completed/progress.total*100):0}/><span>{t("settings.archive.processed",{completed:progress.completed,total:progress.total})}</span></div>}
      {error&&<div role="alert" className="feature-note is-error">{error}<br/>{t("settings.archive.errorHint")}</div>}
      {plan&&<>
        <div className="workspace-columns">
        <div className="archive-list workspace-targets">{plan.items.map(item=><Checkbox className={"archive-item workspace-target-card"+(excluded.has(item.id)?" is-excluded":"")} key={item.id} aria-label={item.name} checked={!excluded.has(item.id)} disabled={disabled||busy!==null} onChange={e=>{setExcluded(old=>{const next=new Set(old);if(e.target.checked)next.delete(item.id);else next.add(item.id);return next;});setConfirmed(false);}}>
          <span><strong>{item.name}</strong><small title={item.source}>{item.source}</small><small title={item.destination}>→ {item.destination}</small></span>
        </Checkbox>)}</div>
        <aside className="workspace-retained"><div className="workspace-target-heading"><strong>{t("settings.archive.retained",{count:plan.retained.length})}</strong></div><ul>{plan.retained.map((item,index)=><li key={item.path+index}><strong title={item.path}>{item.path}</strong><small>{item.reason}</small></li>)}</ul></aside>
        </div>
        <div className="workspace-footer">
        <p className="organization-summary" role="status">{t("settings.archive.summary",{count:selected.length,retained:plan.retained.length})}</p>
        <div className="archive-confirm"><Checkbox checked={confirmed} disabled={busy!==null||!selected.length} onChange={e=>setConfirmed(e.target.checked)}>{t("settings.archive.confirm")}</Checkbox>
          <Button type="primary" danger disabled={!canExecuteArchive(plan,excluded,confirmed,busy!==null,disabled)} loading={busy==="execute"} onClick={()=>void run("execute")}>{t("settings.archive.execute")}</Button></div>
        <Button disabled={busy!==null} onClick={()=>{setPlan(null);setConfirmed(false);}}>{t("settings.archive.cancelPreview")}</Button>
        </div>
      </>}
      <h3>{t("settings.archive.history")}</h3>
      {history.length===0&&<p>{t("settings.archive.emptyHistory")}</p>}
      {history.map(entry=><details className="archive-history" key={entry.id} open={entry.canRecover}>
        <summary>{t("settings.archive.states."+entry.state)} · {entry.items.length} · {new Date(entry.createdAt*1000).toLocaleString()}</summary>
        <p>{entry.root}</p><ul>{entry.items.map((item,index)=><li key={item.source+index}><strong>{item.name}</strong> · {t("settings.archive.statuses."+item.status)}<small>{item.source} → {item.destination}</small>{item.error&&<span role="alert">{item.error}</span>}</li>)}</ul>
        <div className="card-actions">
          {entry.canRecover&&<Button disabled={disabled||busy!==null} onClick={()=>void run("recover",entry.id)}>{t("settings.archive.recover")}</Button>}
          {entry.canUndo&&<Button disabled={disabled||busy!==null||entry.canRecover} onClick={()=>void run("undo",entry.id)}>{t("settings.archive.undo")}</Button>}
        </div><p className="card-description">{t("settings.archive.undoHint")}</p>
      </details>)}
    </div>
  </section>;
}
