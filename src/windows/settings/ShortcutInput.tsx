import {useEffect, useRef, useState} from "react";
import {Button, Input, type InputRef} from "antd";
import {shortcutFromEvent} from "../search/searchShortcuts";

/** 支持手动输入，也可直接录入组合键；Tab 继续用于切换焦点。 */
export function ShortcutInput({id, value, disabled, english, onChange, onInvalid}: {
  id:string; value:string; disabled:boolean; english:boolean; onChange:(value:string)=>void; onInvalid:()=>void;
}) {
  const [recording,setRecording]=useState(false);
  const input=useRef<InputRef>(null);
  useEffect(()=>{if(recording)input.current?.focus();},[recording]);
  useEffect(()=>{if(disabled)setRecording(false);},[disabled]);
  return <div className="shortcut-input">
    <Input ref={input} id={id} value={value} disabled={disabled} readOnly={recording} autoComplete="off" spellCheck={false}
      placeholder={recording?(english?"Press a shortcut…":"请按下快捷键…"):undefined}
      aria-label={recording?(english?"Press a shortcut; Tab cancels":"请按下快捷键，Tab 取消录入"):undefined}
      onChange={event=>onChange(event.target.value)} onBlur={()=>setRecording(false)}
      onKeyDown={event=>{
        if(!recording)return;
        if(event.key==="Tab"){setRecording(false);return;}
        event.preventDefault();event.stopPropagation();
        if(event.nativeEvent.isComposing||["Control","Alt","Shift","Meta"].includes(event.key))return;
        const key=shortcutFromEvent({...event,composing:event.nativeEvent.isComposing});
        if(!key){onInvalid();return;}
        onChange(key);setRecording(false);
      }}/>
    <Button htmlType="button" disabled={disabled} aria-pressed={recording} onMouseDown={event=>event.preventDefault()} onClick={()=>setRecording(value=>!value)}>{recording?(english?"Cancel":"取消"):(english?"Record":"录入")}</Button>
  </div>;
}
