import type {ArchivePlan} from "@/ipc/types";

/** Only backend-issued item identities may enter the archive command. */
export function archiveSelection(plan:ArchivePlan|null,excluded:ReadonlySet<string>):string[]{
  return plan?.items.filter(item=>!excluded.has(item.id)).map(item=>item.id)??[];
}
export function canExecuteArchive(plan:ArchivePlan|null,excluded:ReadonlySet<string>,confirmed:boolean,busy:boolean,disabled:boolean):boolean{
  return !disabled&&!busy&&confirmed&&archiveSelection(plan,excluded).length>0;
}
export function archiveExclusions(plan:ArchivePlan,excluded:ReadonlySet<string>):string[]{
  return [...new Set(plan.items.filter(item=>excluded.has(item.id)).map(item=>item.id))];
}
