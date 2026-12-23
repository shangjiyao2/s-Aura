import type {RecentSearch, SearchScope} from "@/ipc/types";
export function SearchScopeControl({scope,disabled,english,onChange}:{scope:SearchScope;disabled:boolean;english:boolean;onChange:(scope:SearchScope)=>void}) {
  return <div className="search-scope-control">
    <div className="scope-buttons" role="group" aria-label={english?"Search scope":"搜索范围"}>
      <button data-testid="scope-quick" aria-pressed={scope==="quick"} disabled={disabled} onClick={()=>onChange("quick")}>{english?"Quick":"快速"}</button>
      <button data-testid="scope-all" aria-pressed={scope==="all"} disabled={disabled} onClick={()=>onChange("all")}>{english?"Full disk":"全盘"}</button>
    </div><span className="scope-description">{scope==="quick"?(english?"Apps + desktop top level":"应用＋桌面顶层"):(english?"Apps + Everything indexed locations":"应用＋Everything 索引范围")}</span>
  </div>;
}
export function RecentSearches({entries,disabled,english,onReplay,onRemove,onClear}:{entries:RecentSearch[];disabled:boolean;english:boolean;onReplay:(entry:RecentSearch)=>void;onRemove:(id:string)=>void;onClear:()=>void}) {
  return <section className="recent-searches" data-testid="recent-searches">
    <div className="section-heading"><span>{english?"Recent searches":"最近搜索"}</span><button className="text-button" data-testid="history-clear" disabled={disabled||!entries.length} onClick={onClear}>{english?"Clear":"清空记录"}</button></div>
    {entries.length?<div className="history-list">{entries.map(entry=><div className="history-item" key={entry.id} data-history-id={entry.id}>
      <button className="history-query" disabled={disabled} title={entry.query} onClick={()=>onReplay(entry)}><span>{entry.query}</span><small>{entry.scope==="quick"?(english?"Quick":"快速"):(english?"Full disk":"全盘")} · {({all:english?"All":"全部",apps:english?"Apps":"应用",file:english?"Files":"文件",folder:english?"Folders":"文件夹"})[entry.view]}</small></button>
      <button className="icon-button history-remove" disabled={disabled} aria-label={(english?"Remove search: ":"移除搜索：")+entry.query} onClick={()=>onRemove(entry.id)}>×</button>
    </div>)}</div>:<p className="section-empty">{english?"Completed searches appear here after the input settles.":"输入停稳、搜索完成后，记录会显示在这里。"}</p>}
  </section>;
}
