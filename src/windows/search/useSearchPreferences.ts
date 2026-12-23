import {useCallback, useEffect, useRef, useState} from "react";
import {clearRecentSearches, getSearchPreferences, onSearchPreferencesChanged, rememberSearch, removeRecentSearch, setSearchScope} from "@/ipc";
import type {RecentSearchInput, SearchPreferences, SearchScope} from "@/ipc/types";

export function useSearchPreferences(host:boolean) {
  const [data,setData]=useState<SearchPreferences>({scope:"all",history:[]});
  const [ready,setReady]=useState(!host);
  const [busy,setBusy]=useState(false);
  const [changingScope,setChangingScope]=useState(false);
  const [error,setError]=useState<string|null>(null);
  const mounted=useRef(true), queue=useRef<Promise<unknown>>(Promise.resolve());
  const pending=useRef(0), scopePending=useRef(false);
  const eventCount=useRef(0);
  const reload=useCallback(async()=>{
    if(!host)return;
    setReady(false);
    const version=eventCount.current;
    try{const next=await getSearchPreferences();if(mounted.current){if(version===eventCount.current)setData(next);setReady(true);setError(null);}}
    catch(reason){if(mounted.current)setError(String(reason));}
  },[host]);
  useEffect(()=>{
    mounted.current=true;let disposed=false;let unlisten:(()=>void)|undefined;
    if(host)void onSearchPreferencesChanged((next)=>{if(!disposed){eventCount.current++;setData(next);setReady(true);setError(null);}})
      .then((stop)=>{if(disposed)stop();else unlisten=stop;}).catch(()=>{});
    void reload();return()=>{disposed=true;mounted.current=false;unlisten?.();};
  },[host,reload]);
  const run=useCallback((action:()=>Promise<SearchPreferences>, valid:()=>boolean=()=>true):Promise<boolean>=>{
    if(!host)return Promise.resolve(false);
    pending.current++;setBusy(true);
    const task=queue.current.then(async()=>{
      if(!mounted.current||!valid())return false;
      const version=eventCount.current;
      try{const next=await action();if(mounted.current){if(version===eventCount.current)setData(next);setError(null);}return true;}
      catch(reason){if(mounted.current)setError(String(reason));return false;}
    });
    queue.current=task.catch(()=>false);
    return task.finally(()=>{pending.current--;if(mounted.current)setBusy(pending.current>0);});
  },[host]);
  const changeScope=useCallback(async(scope:SearchScope)=>{
    scopePending.current=true;
    setChangingScope(true);
    try{return await run(()=>setSearchScope(scope));}finally{scopePending.current=false;if(mounted.current)setChangingScope(false);}
  },[run]);
  const remember=useCallback((entry:RecentSearchInput, valid:()=>boolean=()=>true)=>run(()=>rememberSearch(entry),valid),[run]);
  return {data,ready,busy,changingScope,error,reload,changeScope,remember,scopePending,
    remove:(id:string)=>run(()=>removeRecentSearch(id)),clear:()=>run(clearRecentSearches)};
}
