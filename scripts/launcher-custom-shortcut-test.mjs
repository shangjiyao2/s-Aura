import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";

export async function runCustomShortcutChecks({fixture,data,cdp,until,control,targets,connect,reopenOnly}) {
  const checks=[];
  const key=(value,extra={})=>cdp.evaluate(`document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key:${JSON.stringify(value)},bubbles:true,...${JSON.stringify(extra)}}));true`);
  const input=value=>cdp.evaluate(`(()=>{const input=document.querySelector('[data-testid=search-input]');input.focus();Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,${JSON.stringify(value)});input.dispatchEvent(new Event('input',{bubbles:true}));return true;})()`);
  const sizeFile=path.join(fixture,"config","search-window.json");
  const assertSize=async()=>until(async()=>/width: 940(?:\.0)?, height: 660(?:\.0)?/.test(await control("SEARCH_SIZE")),"native remembered 940x660");
  const reopen=async()=>{
    await cdp.evaluate(`document.querySelector('button[aria-label=关闭]').click();true`);
    await until(async()=>!(await targets()).some(item=>item.url.includes("search.html")),"closed search");
    cdp.close();await control("OPEN");
    cdp=await connect(await until(async()=>(await targets()).find(item=>item.url.includes("search.html")),"reopened search"));
    await until(()=>cdp.evaluate(`!!document.querySelector('[data-testid=search-input]') && !document.querySelector('[data-testid=scope-quick]').disabled`),"reopened preferences");
    await assertSize();
  };
  await until(()=>cdp.evaluate(`!!document.querySelector('[data-testid=search-input]') && !document.querySelector('[data-testid=scope-quick]').disabled`),"ready preferences");
  if(reopenOnly){
    assert.equal((await cdp.invoke("get_search_preferences")).shortcuts.focus,"Ctrl+Shift+F");
    assert.equal((await cdp.invoke("get_search_hotkey")).shortcut,"Ctrl+Alt+Shift+F22");
    await assertSize();await key("a",{altKey:true});
    await until(()=>cdp.evaluate(`document.querySelector('[data-testid=tab-apps]').classList.contains('active')`),"custom key after full process restart");
    checks.push("Full process restart restores native size, global shortcut and custom local actions");
    return {cdp,checks};
  }
  const defaults={focus:"Ctrl+K",focusAlternate:"Ctrl+L",home:"Ctrl+1",all:"Ctrl+2",apps:"Ctrl+3",folder:"Ctrl+4",file:"Ctrl+5",scope:"Ctrl+Alt+S",refresh:"Ctrl+R",reveal:"Ctrl+Enter",previous:"Alt+ArrowLeft",next:"Alt+ArrowRight",down:"ArrowDown",up:"ArrowUp",left:"ArrowLeft",right:"ArrowRight",open:"Enter",dismiss:"Escape"};
  await cdp.invoke("set_search_shortcuts",{shortcuts:defaults});
  await cdp.invoke("set_search_scope",{scope:"all"});
  await key("3",{ctrlKey:true});await input("搜索联调应用");
  await until(()=>cdp.evaluate(`document.querySelectorAll('.app-card-main').length===1`),"single app");
  await key("ArrowDown");
  assert(await cdp.evaluate(`document.activeElement===document.querySelector('.app-card-main')`),"Down focuses app instead of input");
  await key("ArrowUp");assert(await cdp.evaluate(`document.activeElement===document.querySelector('[data-testid=search-input]')`),"Up returns to input");
  if(data){
    await key("5",{ctrlKey:true});await input(data.token);
    await until(()=>cdp.evaluate(`document.querySelectorAll('.file-row-main').length>1`),"file results");
    await key("ArrowDown");assert(await cdp.evaluate(`document.activeElement===document.querySelector('.file-row-main')`));
    await key("ArrowDown");assert(await cdp.evaluate(`document.activeElement===document.querySelectorAll('.file-row-main')[1]`));
    await key("ArrowUp");assert(await cdp.evaluate(`document.activeElement===document.querySelector('.file-row-main')`));
    await key("ArrowUp");assert(await cdp.evaluate(`document.activeElement===document.querySelector('[data-testid=search-input]')`));
  }
  checks.push("Down moves real focus to first app/file; result navigation and Up-to-input work");
  await cdp.evaluate(`document.querySelector('button[aria-label=设置]').click();true`);
  const settings=await connect(await until(async()=>(await targets()).find(item=>item.url.includes("settings.html")),"settings"));
  try{
    await until(()=>settings.evaluate(`!!document.querySelector('#shortcut-focus') && !document.querySelector('#shortcut-focus').disabled`),"shortcut settings");
    const record=async(selector,value,extra)=>{
      await settings.evaluate(`document.querySelector(${JSON.stringify(selector)}).closest('.shortcut-input').querySelector('button').click();true`);
      await until(()=>settings.evaluate(`document.activeElement===document.querySelector(${JSON.stringify(selector)})`),"recording focus");
      await settings.evaluate(`document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key:${JSON.stringify(value)},bubbles:true,...${JSON.stringify(extra)}}));true`);
    };
    const type=async(selector,value)=>settings.evaluate(`(()=>{const input=document.querySelector(${JSON.stringify(selector)});Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,${JSON.stringify(value)});input.dispatchEvent(new Event('input',{bubbles:true}));return true;})()`);
    await record("#search-shortcut","F22",{ctrlKey:true,altKey:true,shiftKey:true});
    assert.equal(await settings.evaluate(`document.querySelector('#search-shortcut').value`),"Ctrl+Alt+Shift+F22");
    await settings.evaluate(`document.querySelector('.shortcut-form button[type=submit]').click();true`);
    await until(async()=>{const state=await settings.invoke("get_search_hotkey");return state.shortcut==="Ctrl+Alt+Shift+F22"&&state.registered;},"recorded global shortcut saved");
    await until(()=>settings.evaluate(`!document.querySelector('#shortcut-focus').disabled`),"settings idle");
    await record("#shortcut-focus","F",{ctrlKey:true,shiftKey:true});
    await type("#shortcut-apps","Alt+A");await type("#shortcut-down","Ctrl+J");
    await type("#shortcut-open","Alt+Enter");await type("#shortcut-dismiss","Ctrl+Q");
    await settings.evaluate(`document.querySelector('.local-shortcuts-form button[type=submit]').click();true`);
    await until(async()=>(await settings.invoke("get_search_preferences")).shortcuts.focus==="Ctrl+Shift+F","custom local shortcuts saved");
    const saved=(await settings.invoke("get_search_preferences")).shortcuts;
    assert.equal(JSON.parse(fs.readFileSync(path.join(fixture,"config","search-preferences.json"),"utf8")).shortcuts.apps,"Alt+A");
    await assert.rejects(()=>settings.invoke("set_search_shortcuts",{shortcuts:{...saved,focus:saved.apps}}));
    await assert.rejects(()=>settings.invoke("set_search_shortcuts",{shortcuts:{...saved,focus:"Ctrl+Alt+Shift+F22"}}));
    await assert.rejects(()=>settings.invoke("set_search_hotkey",{shortcut:saved.focus}));
    assert.deepEqual((await settings.invoke("get_search_preferences")).shortcuts,saved);
    checks.push("Global/local key recording and manual input save; duplicates and global conflicts preserve previous settings");
    for(const width of [800,320]){
      await settings.send("Emulation.setDeviceMetricsOverride",{width,height:900,deviceScaleFactor:1,mobile:false});
      assert(await settings.evaluate(`document.documentElement.scrollWidth<=window.innerWidth && document.querySelector('.settings-scroll').scrollWidth<=document.querySelector('.settings-scroll').clientWidth`),"shortcut settings overflow");
      fs.writeFileSync(path.join(fixture,`custom-shortcuts-${width}.png`),Buffer.from((await settings.send("Page.captureScreenshot",{format:"png"})).data,"base64"));
    }
    await settings.send("Emulation.clearDeviceMetricsOverride");
  }finally{settings.close();}
  await input("搜索联调应用");await key("a",{altKey:true});
  await until(()=>cdp.evaluate(`document.querySelector('[data-testid=tab-apps]').classList.contains('active') && document.querySelectorAll('.app-card-main').length===1`),"custom AltA view");
  await key("j",{ctrlKey:true});assert(await cdp.evaluate(`document.activeElement===document.querySelector('.app-card-main')`));
  await key("F",{ctrlKey:true,shiftKey:true});assert(await cdp.evaluate(`document.activeElement===document.querySelector('[data-testid=search-input]') && document.activeElement.selectionStart===0`));
  await key("k",{ctrlKey:true});await key("5",{ctrlKey:true});await key("3",{ctrlKey:true});
  assert(await cdp.evaluate(`document.querySelector('[data-testid=tab-file]').classList.contains('active')`),"old Ctrl3 removed");
  await key("q",{ctrlKey:true});assert.equal(await cdp.evaluate(`document.querySelector('[data-testid=search-input]').value`),"");
  checks.push("Saved custom view/focus/navigation/dismiss keys execute immediately and replaced keys stop switching views");
  assert.equal((await control("SEARCH_RESIZE")).trim(),"Ok(())");await assertSize();
  await until(()=>fs.existsSync(sizeFile)&&JSON.parse(fs.readFileSync(sizeFile,"utf8")).width===940,"size persisted");
  await reopen();await control("SEARCH_MAXIMIZE");
  await until(()=>cdp.invoke("plugin:window|is_maximized",{label:"search"}),"maximized");
  await reopen();await control("SEARCH_MINIMIZE");await control("OPEN");await assertSize();await reopen();
  checks.push("Native custom size survives close/reopen, maximized close and minimize/restore without overwriting normal size");
  assert.equal((await cdp.invoke("get_search_preferences")).shortcuts.focus,"Ctrl+Shift+F");
  await key("a",{altKey:true});await until(()=>cdp.evaluate(`document.querySelector('[data-testid=tab-apps]').classList.contains('active')`),"custom keys after reopen");
  checks.push("Recreated WebView restores custom shortcuts; 800/320px settings have no horizontal overflow");
  await input("搜索联调应用");
  await until(()=>cdp.evaluate(`document.querySelectorAll('.app-card-main').length===1`),"synthetic app for custom open");
  const helper=(await cdp.invoke("launcher_snapshot")).apps.find(app=>app.name==="搜索联调应用");
  await key("j",{ctrlKey:true});await key("Enter",{altKey:true});
  await until(async()=>!(await targets()).some(item=>item.url.includes("search.html")),"custom open launches helper and closes search");
  cdp.close();await control("OPEN");
  cdp=await connect(await until(async()=>(await targets()).find(item=>item.url.includes("search.html")),"search after custom launch"));
  await until(()=>cdp.evaluate(`!!document.querySelector('[data-testid=search-input]')`),"search UI after custom launch");
  await until(async()=>(await cdp.invoke("launcher_snapshot")).apps.find(app=>app.id===helper.id).launchCount===helper.launchCount+1,"exactly one synthetic launch");
  checks.push("Custom Alt+Enter opens only the synthetic fixture, records exactly one launch and closes search");
  return {cdp,checks};
}
