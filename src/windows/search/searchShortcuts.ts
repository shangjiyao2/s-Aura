import type {SearchView} from "./fileModel";
import type {SearchShortcutBindings, SearchShortcutId} from "@/ipc/types";
export type SearchShortcut={type:"focus"|"scope"|"refresh"|"reveal"|"open"|"dismiss"}|{type:"view";view:SearchView}|{type:"page";delta:-1|1}|{type:"navigate";key:string};
export const DEFAULT_SEARCH_SHORTCUTS: SearchShortcutBindings = {
  focus:"Ctrl+K",focusAlternate:"Ctrl+L",home:"Ctrl+1",all:"Ctrl+2",apps:"Ctrl+3",folder:"Ctrl+4",file:"Ctrl+5",
  scope:"Ctrl+Alt+S",refresh:"Ctrl+R",reveal:"Ctrl+Enter",previous:"Alt+ArrowLeft",next:"Alt+ArrowRight",
  down:"ArrowDown",up:"ArrowUp",left:"ArrowLeft",right:"ArrowRight",open:"Enter",dismiss:"Escape",
};
export const SEARCH_SHORTCUT_IDS = Object.keys(DEFAULT_SEARCH_SHORTCUTS) as SearchShortcutId[];
type KeyEvent={key:string;ctrlKey:boolean;altKey:boolean;shiftKey:boolean;metaKey:boolean;composing?:boolean;dialog?:boolean;menu?:boolean};
const namedKeys:Record<string,string>={space:"Space",spacebar:"Space",enter:"Enter",return:"Enter",esc:"Escape",escape:"Escape",arrowup:"ArrowUp",arrowdown:"ArrowDown",arrowleft:"ArrowLeft",arrowright:"ArrowRight",home:"Home",end:"End",pageup:"PageUp",pagedown:"PageDown",insert:"Insert",delete:"Delete",backspace:"Backspace"};
export function normalizeShortcut(value:string):string|null {
  if(!value.trim()||value.length>80)return null;
  const modifiers=new Set<string>();let key:string|undefined;
  for(const token of value.split("+").map(part=>part.trim().toLowerCase())){
    const modifier=token==="ctrl"||token==="control"?"Ctrl":token==="alt"?"Alt":token==="shift"?"Shift":null;
    if(modifier){if(modifiers.has(modifier))return null;modifiers.add(modifier);continue;}
    if(key)return null;
    key=namedKeys[token]||(/^[a-z0-9]$/.test(token)?token.toUpperCase():/^f([1-9]|1[0-9]|2[0-4])$/.test(token)&&token!=="f12"?token.toUpperCase():undefined);
    if(!key)return null;
  }
  if(!key||(!modifiers.has("Ctrl")&&!modifiers.has("Alt")&&(/^[A-Z0-9]$/.test(key)||key==="Space")))return null;
  return [...["Ctrl","Alt","Shift"].filter(name=>modifiers.has(name)),key].join("+");
}
export function shortcutFromEvent(event:KeyEvent):string|null {
  if(event.composing||event.metaKey)return null;
  const key=event.key===" "?"Space":event.key;
  return normalizeShortcut([...event.ctrlKey?["Ctrl"]:[],...event.altKey?["Alt"]:[],...event.shiftKey?["Shift"]:[],key].join("+"));
}
export function searchShortcut(event:KeyEvent,bindings:SearchShortcutBindings=DEFAULT_SEARCH_SHORTCUTS):SearchShortcut|null {
  if(event.composing||event.metaKey)return null;
  const value=shortcutFromEvent(event);if(!value)return null;
  const id=SEARCH_SHORTCUT_IDS.find(name=>bindings[name]===value);if(!id)return null;
  if(event.dialog&&id!=="dismiss")return null;
  if(event.menu&&!["focus","focusAlternate","dismiss"].includes(id))return null;
  if(id==="focus"||id==="focusAlternate")return {type:"focus"};
  if(["home","all","apps","folder","file"].includes(id))return {type:"view",view:id as SearchView};
  if(id==="previous"||id==="next")return {type:"page",delta:id==="previous"?-1:1};
  const navigation:Partial<Record<SearchShortcutId,string>>={down:"ArrowDown",up:"ArrowUp",left:"ArrowLeft",right:"ArrowRight"};
  if(navigation[id])return {type:"navigate",key:navigation[id]!};
  return {type:id as "scope"|"refresh"|"reveal"|"open"|"dismiss"};
}
