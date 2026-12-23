import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
export async function runShortcutChecks({fixture,data,cdp,until,click,setInput,control,targets,connect}){
  const checks=[];
  await until(()=>cdp.evaluate(`!document.querySelector('[data-testid=scope-quick]').disabled`),'preferences');
  const apps=await cdp.invoke('launcher_snapshot');const helper=apps.apps.find(item=>item.name==='搜索联调应用');assert(helper);
  const key=(value,extra={})=>cdp.evaluate(`(()=>{const target=document.activeElement||document.querySelector('[data-testid=search-input]');target.dispatchEvent(new KeyboardEvent('keydown',{key:${JSON.stringify(value)},bubbles:true,ctrlKey:true,...${JSON.stringify(extra)}}));return true;})()`);
  await cdp.evaluate(`document.querySelector('[data-testid=search-input]').focus();true`);
  await key('3');await until(()=>cdp.evaluate(`document.querySelector('[data-testid=tab-apps]').classList.contains('active')`),'Ctrl3 applications');
  await setInput('[data-testid=search-input]','smkoe');
  const card=`.app-card-main[data-app-id='${helper.id}']`;
  await until(()=>cdp.evaluate(`!!document.querySelector(${JSON.stringify(card)})`),'app typo match');
  await cdp.evaluate(`document.querySelector(${JSON.stringify(card)}).focus();true`);
  await key('k');assert(await cdp.evaluate(`document.activeElement===document.querySelector('[data-testid=search-input]') && document.activeElement.selectionStart===0 && document.activeElement.selectionEnd===5`));
  await cdp.evaluate(`document.querySelector(${JSON.stringify(card)}).focus();true`);
  await control('HOTKEY_MESSAGE');
  await until(()=>cdp.evaluate(`document.activeElement===document.querySelector('[data-testid=search-input]') && document.activeElement.selectionEnd===5`),'repeat global focus event');
  await key('Enter');assert(await cdp.evaluate(`!!document.querySelector(${JSON.stringify(card)})`));
  await setInput('[data-testid=search-input]','搜索应用');await until(()=>cdp.evaluate(`!!document.querySelector(${JSON.stringify(card)})`),'Chinese subsequence match');
  await setInput('[data-testid=search-input]','搜索联涂应用');await until(()=>cdp.evaluate(`!!document.querySelector(${JSON.stringify(card)})`),'Chinese single typo match');
  await setInput('[data-testid=search-input]','ssldyy');await until(()=>cdp.evaluate(`!!document.querySelector(${JSON.stringify(card)})`),'pinyin initials match');
  await setInput('[data-testid=search-input]','sousuolian');await until(()=>cdp.evaluate(`!!document.querySelector(${JSON.stringify(card)})`),'pinyin full prefix match');
  fs.writeFileSync(path.join(fixture,'fuzzy-apps.png'),Buffer.from((await cdp.send('Page.captureScreenshot',{format:'png'})).data,'base64'));
  checks.push('App typo, Chinese subsequence and pinyin matching; Ctrl3/CtrlK and repeated global-focus event passed');
  if((await cdp.invoke('get_search_preferences')).scope==='quick'){await key('s',{altKey:true});await until(()=>cdp.evaluate(`document.querySelector('[data-testid=scope-all]').getAttribute('aria-pressed')==='true'`),'CtrlAltS Full scope');}
  await key('5');await until(()=>cdp.evaluate(`document.querySelector('[data-testid=tab-file]').classList.contains('active')`),'Ctrl5 files');
  const query='文件00 '+data.token;await setInput('[data-testid=search-input]',query);
  await until(()=>cdp.evaluate(`document.querySelectorAll('.file-result-row').length===1 && document.querySelector('.file-row-name').textContent.includes('文件00')`),'real unordered keywords');
  await cdp.evaluate(`document.querySelector('.file-row-main').focus();true`);await key('l');assert(await cdp.evaluate(`document.activeElement===document.querySelector('[data-testid=search-input]')`));
  fs.writeFileSync(path.join(fixture,'fuzzy-files.png'),Buffer.from((await cdp.send('Page.captureScreenshot',{format:'png'})).data,'base64'));
  await setInput('[data-testid=search-input]',data.token);await until(()=>cdp.evaluate(`document.querySelectorAll('.file-result-row').length===50`),'first file page');
  await key('ArrowRight',{ctrlKey:false,altKey:true});await until(()=>cdp.evaluate(`document.querySelectorAll('.file-result-row').length===13`),'AltRight next page');
  await key('ArrowLeft',{ctrlKey:false,altKey:true});await until(()=>cdp.evaluate(`document.querySelectorAll('.file-result-row').length===50`),'AltLeft previous page');
  await cdp.evaluate(`window.__shortcutReload=false;window.__shortcutObserver=new MutationObserver(()=>{if(document.querySelectorAll('.file-result-row').length===0)window.__shortcutReload=true;});window.__shortcutObserver.observe(document.querySelector('.launcher-content'),{childList:true,subtree:true});true`);
  await key('r');await until(()=>cdp.evaluate(`window.__shortcutReload===true && document.querySelectorAll('.file-result-row').length===50`),'CtrlR fresh results');
  await cdp.evaluate(`window.__shortcutObserver.disconnect();true`);
  checks.push('Real Everything unordered keywords, Ctrl5/CtrlL, Alt-arrow paging and CtrlR refresh passed');
  await key('s',{altKey:true});await until(()=>cdp.evaluate(`document.querySelector('[data-testid=scope-quick]').getAttribute('aria-pressed')==='true' && document.querySelectorAll('.file-result-row').length===0`),'CtrlAltS Quick scope');
  await key('1');await until(()=>cdp.evaluate(`document.querySelector('[data-testid=tab-home]').classList.contains('active')`),'Ctrl1 Home');
  await cdp.evaluate(`document.querySelector('[data-testid=search-input]').dispatchEvent(new KeyboardEvent('keydown',{key:'3',ctrlKey:true,isComposing:true,bubbles:true}));true`);
  assert(await cdp.evaluate(`document.querySelector('[data-testid=tab-home]').classList.contains('active')`),'IME composing events must not switch views');
  await click('button[aria-label^=应用操作]');
  await until(()=>cdp.evaluate(`!!document.querySelector('.app-menu')`),'alias menu');
  await cdp.evaluate(`[...document.querySelectorAll('.app-menu button')].find(button=>button.textContent.includes('编辑别名')).click();true`);
  await until(()=>cdp.evaluate(`!!document.querySelector('[role=dialog] textarea')`),'alias dialog');
  await cdp.evaluate(`document.querySelector('textarea').focus();true`);await key('k');
  assert(await cdp.evaluate(`document.activeElement.tagName==='TEXTAREA'`),'modal shortcut guard keeps focus in alias form');
  await key('Escape',{ctrlKey:false});await until(()=>cdp.evaluate(`!document.querySelector('[role=dialog]')`),'alias dialog closed');
  await click('button[aria-label=设置]');
  const target=await until(async()=> (await targets()).find(item=>item.url.includes('settings.html')),'unified settings window');
  const settings=await connect(target);
  try{
    await until(()=>settings.evaluate(`document.querySelector('.settings-header h1')?.textContent==='搜索' && !!document.querySelector('#search-shortcut')`),'unified search settings');
    assert.equal(await cdp.evaluate(`document.querySelectorAll('[role=dialog]').length`),0,'settings opens its own window');
    await settings.evaluate(`document.querySelector('.shortcuts-help summary').click();true`);
    assert.equal(await settings.evaluate(`document.querySelectorAll('.shortcuts-help kbd').length`),6);
    fs.writeFileSync(path.join(fixture,'search-shortcuts.png'),Buffer.from((await settings.send('Page.captureScreenshot',{format:'png'})).data,'base64'));
  }finally{settings.close();}
  checks.push('Scope switching, Home shortcut, IME composing guard and alias modal shortcut guard passed; unified search keyboard help captured');
  return checks;
}

export async function runSettingsChecks({fixture,cdp,until,click,control,targets,connect}) {
  const checks=[];
  const original=await cdp.invoke('load_settings');
  assert(original.desktopEnabled && original.searchEnabled);
  await click('[data-testid=window-maximize]');
  await until(()=>cdp.invoke('plugin:window|is_maximized',{label:'search'}),'native search maximized');
  await until(()=>cdp.evaluate(`document.querySelector('.launcher-shell').classList.contains('is-maximized') && document.querySelector('[data-testid=window-maximize]').getAttribute('aria-label')==='还原窗口'`),'maximized search UI state');
  fs.writeFileSync(path.join(fixture,'search-maximized.png'),Buffer.from((await cdp.send('Page.captureScreenshot',{format:'png'})).data,'base64'));
  await click('[data-testid=window-maximize]');
  await until(async()=>!await cdp.invoke('plugin:window|is_maximized',{label:'search'}),'native search restored');
  checks.push('Search maximize/restore button changes actual native window state and accessible label');

  await click('button[aria-label=设置]');
  const target=await until(async()=> (await targets()).find(item=>item.url.includes('settings.html')),'unified settings window');
  const settings=await connect(target);
  let search=cdp;
  const settingsClick=selector=>settings.evaluate(`document.querySelector(${JSON.stringify(selector)}).click();true`);
  const nav=label=>settings.evaluate(`[...document.querySelectorAll('.settings-nav button')].find(button=>button.textContent===${JSON.stringify(label)}).click();true`);
  const settingsInput=(selector,value)=>settings.evaluate(`(()=>{const input=document.querySelector(${JSON.stringify(selector)});Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,${JSON.stringify(value)});input.dispatchEvent(new Event('input',{bubbles:true}));return true;})()`);
  const waitSaved=async()=>until(()=>settings.evaluate(`!document.querySelector('.settings-save-status').textContent.includes('正在保存')`),'settings save finished');
  try {
    await until(()=>settings.evaluate(`document.querySelector('.settings-header h1')?.textContent==='搜索' && !!document.querySelector('#search-shortcut') && !document.querySelector('#search-shortcut').disabled`),'search settings loaded');
    assert.deepEqual(await settings.evaluate(`[...document.querySelectorAll('.settings-nav button')].map(button=>button.textContent)`),['总体设置','桌面整理','搜索','外观','关于']);
    assert.equal(await search.evaluate(`document.querySelectorAll('[role=dialog]').length`),0);
    await settingsClick('.shortcuts-help summary');
    assert.equal(await settings.evaluate(`document.querySelectorAll('.shortcuts-help kbd').length`),6);
    checks.push('Search settings opens a separate real window with five menus and keyboard help');

    for(const width of [800,1440,320]) {
      await settings.send('Emulation.setDeviceMetricsOverride',{width,height:900,deviceScaleFactor:1,mobile:false});
      assert(await settings.evaluate(`document.documentElement.scrollWidth<=window.innerWidth && document.querySelector('.settings-scroll').scrollWidth<=document.querySelector('.settings-scroll').clientWidth`),`Settings horizontal overflow at ${width}px`);
      fs.writeFileSync(path.join(fixture,`settings-${width}.png`),Buffer.from((await settings.send('Page.captureScreenshot',{format:'png'})).data,'base64'));
    }
    await settings.send('Emulation.clearDeviceMetricsOverride');
    assert.equal((await control('SETTINGS_MAXIMIZE')).trim(),'Ok(())');
    await until(async()=> (await control('SETTINGS_MAXIMIZED')).trim()==='Ok(true)','native settings maximized');
    assert(await settings.evaluate(`document.documentElement.scrollWidth<=window.innerWidth`));
    fs.writeFileSync(path.join(fixture,'settings-maximized.png'),Buffer.from((await settings.send('Page.captureScreenshot',{format:'png'})).data,'base64'));
    assert.equal((await control('SETTINGS_UNMAXIMIZE')).trim(),'Ok(())');
    await until(async()=> (await control('SETTINGS_MAXIMIZED')).trim()==='Ok(false)','native settings restored');
    checks.push('Settings 800/1440/320px layouts have no horizontal overflow; native maximize/restore verified');

    const before=(await settings.invoke('get_search_preferences')).scope;
    const next=before==='quick'?'all':'quick';
    await settings.evaluate(`[...document.querySelectorAll('.search-settings .ant-segmented-item-label')].find(label=>label.textContent===${JSON.stringify(next==='quick'?'快速':'全盘')}).click();true`);
    await until(async()=> (await settings.invoke('get_search_preferences')).scope===next && await search.evaluate(`document.querySelector('[data-testid=scope-${next}]').getAttribute('aria-pressed')==='true'`),'scope from settings to search');
    await waitSaved();
    await search.evaluate(`document.querySelector('[data-testid=scope-${before}]').click();true`);
    await until(()=>settings.evaluate(`document.querySelector('.search-settings .ant-segmented-item input:checked')?.closest('label')?.textContent===${JSON.stringify(before==='quick'?'快速':'全盘')}`),'scope from search to settings');
    assert.equal(JSON.parse(fs.readFileSync(path.join(fixture,'config','search-preferences.json'),'utf8')).scope,before);
    await search.invoke('remember_search',{entry:{query:'settings-history-check',scope:'quick',view:'apps',fileSort:'name',folderSort:'name'}});
    await until(()=>search.evaluate(`!!document.querySelector('[data-history-id]')`),'history event reaches search');
    await until(()=>settings.evaluate(`[...document.querySelectorAll('button')].some(button=>button.textContent==='清空记录' && !button.disabled)`),'clear history enabled');
    await settings.evaluate(`[...document.querySelectorAll('.search-settings button')].find(button=>button.textContent==='清空记录').click();true`);
    await until(async()=> (await settings.invoke('get_search_preferences')).history.length===0 && await search.evaluate(`document.querySelectorAll('[data-history-id]').length===0`),'history cleared in both windows');
    checks.push('Search scope syncs in both directions; settings clears persisted history in both windows');

    await settingsInput('#search-shortcut','Ctrl+Alt+Shift+F24');
    await settingsClick('.shortcut-form button[type=submit]');
    await until(async()=> {const value=await settings.invoke('get_search_hotkey');return value.shortcut==='Ctrl+Alt+Shift+F24' && value.registered;},'shortcut saved and registered');
    await waitSaved();
    assert.equal(JSON.parse(fs.readFileSync(path.join(fixture,'config','search-hotkey.json'),'utf8')).shortcut,'Ctrl+Alt+Shift+F24');
    const helper=(await settings.invoke('launcher_snapshot')).apps.find(app=>app.name==='搜索联调应用');
    await search.invoke('update_launcher_app',{id:helper.id,patch:{hidden:true}});
    await until(()=>settings.evaluate(`document.querySelector('.settings-hidden-app')?.textContent.includes('搜索联调应用')`),'hidden app appears in settings');
    await settingsClick('.settings-hidden-app button');
    await until(async()=> !(await settings.invoke('launcher_snapshot')).apps.find(app=>app.id===helper.id).hidden,'hidden app restored');
    await waitSaved();
    assert(await search.evaluate(`[...document.querySelectorAll('.app-name')].some(node=>node.textContent==='搜索联调应用')`));
    checks.push('Unified settings saves a real global shortcut and restores hidden apps through real IPC');

    await nav('外观');
    assert.deepEqual(await settings.evaluate(`[...document.querySelectorAll('.theme-option-label')].map(node=>node.textContent)`),['浅色','深色','纯黑','多彩']);
    for(const [label,preset] of [['浅色','light'],['深色','dark'],['纯黑','black'],['多彩','colorful']]) {
      await settings.evaluate(`[...document.querySelectorAll('.theme-option')].find(button=>button.textContent===${JSON.stringify(label)}).click();true`);
      await until(async()=> (await settings.invoke('load_settings')).themePreset===preset && await settings.evaluate(`document.documentElement.dataset.themePreset===${JSON.stringify(preset)}`) && await search.evaluate(`document.documentElement.dataset.themePreset===${JSON.stringify(preset)}`),`${preset} theme in both windows`);
      await waitSaved();
      assert.equal(JSON.parse(fs.readFileSync(path.join(fixture,'config','settings.json'),'utf8')).themePreset,preset);
      if(preset==='black') assert.equal(await settings.evaluate(`getComputedStyle(document.body).backgroundColor`),'rgb(0, 0, 0)');
      fs.writeFileSync(path.join(fixture,`settings-theme-${preset}.png`),Buffer.from((await settings.send('Page.captureScreenshot',{format:'png'})).data,'base64'));
    }
    await settingsClick('button[aria-label=跟随系统]');
    await until(async()=> (await settings.invoke('load_settings')).themePreset==='system','system theme saved');
    await waitSaved();
    await search.evaluate(`document.querySelector('button[aria-label=设置]').click();true`);
    await until(()=>settings.evaluate(`document.querySelector('.settings-header h1').textContent==='搜索'`),'existing settings focuses search menu');
    assert.equal((await targets()).filter(item=>item.url.includes('settings.html')).length,1);
    checks.push('Four requested themes and system mode persist and sync; existing settings window navigates to search');

    await nav('总体设置');
    await settingsClick('button[aria-label=开启桌面整理]');
    await until(async()=> {const value=await settings.invoke('load_settings');return !value.desktopEnabled && value.searchEnabled;},'independent desktop switch off');
    await waitSaved();
    assert((await targets()).some(item=>item.url.includes('search.html')));
    await nav('桌面整理');
    assert(await settings.evaluate(`!!document.querySelector('.feature-note') && [...document.querySelectorAll('.desktop-settings .ant-switch')].every(button=>button.disabled)`));
    await nav('总体设置');
    await settingsClick('button[aria-label=开启桌面整理]');
    await until(async()=> (await settings.invoke('load_settings')).desktopEnabled,'desktop switch on');
    await waitSaved();
    await settingsClick('button[aria-label=开启搜索]');
    await until(async()=> !(await targets()).some(item=>item.url.includes('search.html')),'search closed when disabled');
    search.close();search=undefined;
    await until(async()=> !(await settings.invoke('get_search_hotkey')).registered,'global shortcut released');
    await waitSaved();
    assert((await control('HOTKEY_MESSAGE')).startsWith('Err('));
    await control('OPEN');
    assert(!(await targets()).some(item=>item.url.includes('search.html')));
    await settingsClick('button[aria-label=开启搜索]');
    await until(async()=> (await settings.invoke('get_search_hotkey')).registered,'global shortcut registered after enable');
    await waitSaved();
    assert.equal((await control('OPEN')).trim(),'Ok(())');
    search=await connect(await until(async()=> (await targets()).find(item=>item.url.includes('search.html')),'search recreated'));
    await until(()=>search.evaluate(`!!document.querySelector('[data-testid=search-input]')`),'recreated search UI');
    assert.equal((await settings.invoke('get_search_hotkey')).shortcut,'Ctrl+Alt+Shift+F24');
    const saved=JSON.parse(fs.readFileSync(path.join(fixture,'config','settings.json'),'utf8'));
    assert(saved.desktopEnabled && saved.searchEnabled);
    checks.push('Independent feature toggles persist; search disable destroys window/releases shortcut and re-enable preserves shortcut');
    checks.push('Desktop toggle test covers isolated configuration and disabled controls only; user desktop is never taken over');
    return {cdp:search,checks};
  } catch(error) {
    fs.writeFileSync(path.join(fixture,'settings-failure.png'),Buffer.from((await settings.send('Page.captureScreenshot',{format:'png'})).data,'base64'));
    fs.writeFileSync(path.join(fixture,'settings-failure.json'),JSON.stringify({error:String(error),body:await settings.evaluate('document.body.innerText')},null,2));
    throw error;
  } finally { settings.close(); }
}
