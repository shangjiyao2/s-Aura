import type {RecentSearchInput} from "@/ipc/types";
import type {SearchView} from "./fileModel";
export function searchInput(query:string,scope:RecentSearchInput["scope"],view:SearchView,fileSort:RecentSearchInput["fileSort"],folderSort:RecentSearchInput["folderSort"]):RecentSearchInput|null {
  const text=query.trim();
  return text&&view!=="home" ? {query:text,scope,view,fileSort,folderSort} : null;
}
export function historyKey(input:RecentSearchInput|null):string {
  return input?JSON.stringify([input.query.trim().toLocaleLowerCase(),input.scope,input.view,input.fileSort,input.folderSort]):"";
}
export function shouldRemember(key:string,ready:boolean,settled:boolean,recorded:string,scopeChanging:boolean):boolean {
  return !!key&&ready&&settled&&key!==recorded&&!scopeChanging;
}
