// Real Everything fixture checks, called by the isolated Wry runtime test.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';

export function createEverythingFixtures(fixture, helper) {
  const token = `ev-${Date.now()}-中文`;
  const folder = path.join(fixture, `${token} 空格目录`);
  fs.mkdirSync(folder);
  fs.mkdirSync(path.join(folder, '子目录甲'));
  fs.mkdirSync(path.join(folder, '子目录乙'));
  for (let index = 0; index < 61; index++) {
    fs.writeFileSync(path.join(folder, `${token}-文件${String(index).padStart(2, '0')}.txt`), '联调数据'.repeat(index + 1));
  }
  fs.writeFileSync(path.join(folder, `${token}-emoji-😀.txt`), 'Unicode filename');
  fs.copyFileSync(helper, path.join(folder, `${token}-probe.exe`));
  return { token, folder, total: 63 };
}

const quote = String.fromCharCode(39);
const literal = value => quote + value.split(quote).join(quote + quote) + quote;
const powershell = script => execFileSync('powershell', ['-NoProfile', '-NonInteractive', '-Command', script], { windowsHide: true, stdio: 'pipe' }).toString().trim();

export function loadEverythingFixtures(fixture) {
  const name = fs.readdirSync(fixture).find(name => name.startsWith('ev-') && name.endsWith(' 空格目录'));
  assert(name, 'existing Everything fixture directory');
  return {token:name.slice(0,-' 空格目录'.length),folder:path.join(fixture,name),total:63};
}

export async function runRemainingFileOperations({data,cdp,until,click,setInput,receipt,checks,targets,skipCopy,copyOnly}) {
  const request={query:data.token,category:'file',offset:0,limit:100,sort:'name',requestId:900};
  const page=await cdp.invoke('search_everything',{request});
  const item=page.items.find(item=>item.extension==='txt');assert(item);
  await click('[data-testid=tab-file]');await setInput('[data-testid=search-input]',data.token);
  const row=`.file-row-main[data-result-id='file:${item.id}']`;
  await until(()=>cdp.evaluate(`!!document.querySelector(${JSON.stringify(row)})`),'restored result IDs');
  await click(row);
  if(!skipCopy){
    await cdp.evaluate(`document.querySelector(${JSON.stringify(row)}).closest('article').querySelector('button[aria-label^=复制路径]').click();true`);
    await until(()=>cdp.evaluate(`document.querySelector('.footer-status')?.textContent.includes('路径已复制')`),'remaining copy action');
    assert.equal(powershell(`$text=Get-Clipboard -Raw;if($text -eq ${literal(item.path)}){'MATCH'}else{'MISMATCH'}`),'MATCH');
    checks.push('Selected fixture path copied through the UI and verified');
  }
  if(!copyOnly){
    const previous=JSON.parse(powershell(`$shell=New-Object -ComObject Shell.Application;ConvertTo-Json -InputObject @($shell.Windows()|ForEach-Object{$_.HWND}) -Compress`)||'[]');
    await cdp.evaluate(`document.querySelector(${JSON.stringify(row)}).closest('article').querySelector('button[aria-label^=打开所在位置]').click();true`);
    await until(()=>cdp.evaluate(`document.querySelector('.footer-status')?.textContent.includes('已在资源管理器中定位')`),'accepted remaining reveal');
    await until(()=>{const result=powershell(`$shell=New-Object -ComObject Shell.Application;$before=@(${previous.join(',')});$found=$false;foreach($window in $shell.Windows()){try{if($window.Document.Folder.Self.Path -eq ${literal(item.parentPath)}){$found=@($window.Document.SelectedItems()|ForEach-Object{$_.Path}) -contains ${literal(item.path)};if($found -and $before -notcontains $window.HWND){$window.Quit()}}}catch{}};if($found){'MATCH'}else{'MISMATCH'}`);return result==='MATCH';},'selected fixture in Explorer');
    checks.push('Native reveal selected the fixture; only newly created Explorer windows were closed');
    await setInput('[data-testid=search-input]',`${data.token}-probe.exe`);
    await until(()=>cdp.evaluate(`document.querySelectorAll('.file-result-row').length===1`),'remaining probe result');
    await cdp.evaluate(`document.querySelector('.file-row-main').dispatchEvent(new MouseEvent('dblclick',{bubbles:true}));true`);
    await until(()=>fs.existsSync(receipt)&&fs.readFileSync(receipt,'utf8').includes('args=[]'),'remaining file-open receipt');
    await until(async()=>!(await targets()).some(item=>item.url.includes('search.html')),'close after indexed file open');
    checks.push('Indexed synthetic EXE opened and search window destroyed');
  }
}

export async function runEverythingChecks({ fixture, data, cdp, until, click, setInput, receipt, checks, targets, control }) {
  const { token, folder, total } = data;
  const engine = await until(async () => { const status = await cdp.invoke('get_everything_status'); return status.available && status; }, 'real Everything connection');
  assert(engine.version?.startsWith('1.4.'));
  const request = (category, offset = 0, sort = 'name', query = token) => ({ query, category, offset, limit: 50, sort, requestId: 500 + offset });
  const page = await until(async () => {
    const result = await cdp.invoke('search_everything', { request: request('file') });
    return result.total === total && result;
  }, 'newly indexed fixture files', 15000);
  assert.equal(page.items.length, 50); assert(page.hasMore);
  const tail = await cdp.invoke('search_everything', { request: request('file', 50) });
  assert.equal(tail.items.length, 13); assert(!tail.hasMore);
  assert.equal(new Set([...page.items, ...tail.items].map(item => item.path.toLowerCase())).size, total);
  assert([...page.items, ...tail.items].every(item => item.kind === 'file' && item.parentPath.toLowerCase() === folder.toLowerCase()));
  const folders = await cdp.invoke('search_everything', { request: request('folder') });
  assert.equal(folders.total, 3); assert(folders.items.every(item => item.kind === 'folder'));
  const emoji = await cdp.invoke('search_everything', { request: request('file', 0, 'name', `${token}-emoji-😀`) });
  assert.equal(emoji.total, 1); assert(emoji.items[0].name.includes('😀'));
  const empty = await cdp.invoke('search_everything', { request: request('file', 0, 'name', ' ') });
  assert.equal(empty.total, 0);
  const sorted = await cdp.invoke('search_everything', { request: request('file', 0, 'size') });
  if (sorted.sortApplied) {
    const sizes = sorted.items.map(item => item.size).filter(value => value !== null);
    assert(sizes.every((value, index) => index === 0 || sizes[index - 1] >= value));
  }
  checks.push('Real Everything: Unicode names/paths, file/folder isolation,63 files over two pages, nullable metadata and sorting');
  await click('[data-testid=tab-all]');
  await setInput('[data-testid=search-input]', token);
  await until(() => cdp.evaluate(`document.querySelectorAll('.file-section[data-category=file] .file-result-row').length===12 && document.querySelectorAll('.file-section[data-category=folder] .file-result-row').length===3 && document.querySelectorAll('.app-card').length===1`), 'mixed application/folder/file groups');
  fs.writeFileSync(path.join(fixture, 'everything-mixed.png'), Buffer.from((await cdp.send('Page.captureScreenshot', { format: 'png' })).data, 'base64'));
  await click('[data-testid=tab-file]');
  await until(() => cdp.evaluate(`document.querySelectorAll('.file-result-row.kind-file').length===50`), 'file category first page');
  await click('[data-testid=file-next]');
  await until(() => cdp.evaluate(`document.querySelectorAll('.file-result-row.kind-file').length===13`), 'file category second page');
  await click('[data-testid=file-previous]');
  await until(() => cdp.evaluate(`document.querySelectorAll('.file-result-row.kind-file').length===50`), 'file category previous page');
  fs.writeFileSync(path.join(fixture, 'everything-files.png'), Buffer.from((await cdp.send('Page.captureScreenshot', { format: 'png' })).data, 'base64'));
  await cdp.send('Emulation.setDeviceMetricsOverride', { width: 320, height: 560, deviceScaleFactor: 1, mobile: false });
  assert(await cdp.evaluate('document.documentElement.scrollWidth<=320'));
  fs.writeFileSync(path.join(fixture, 'everything-320.png'), Buffer.from((await cdp.send('Page.captureScreenshot', { format: 'png' })).data, 'base64'));
  await cdp.send('Emulation.clearDeviceMetricsOverride');
  checks.push('Mixed groups and file pagination use real IPC;320px file layout captured');
  // Failure simulation is compiled only into this isolated test target; Everything stays running.
  await control('ENGINE_OFF');
  await click('[data-testid=everything-retry]');
  await until(() => cdp.evaluate(`document.querySelector('.everything-status')?.dataset.engineState==='unavailable'`), 'unavailable status');
  await click('[data-testid=tab-all]');
  await until(() => cdp.evaluate(`document.querySelectorAll('.app-card').length===1 && document.querySelectorAll('.file-result-row').length===0`), 'application search while Everything unavailable');
  await control('ENGINE_ON');
  await click('[data-testid=everything-retry]');
  await until(() => cdp.evaluate(`document.querySelector('.everything-status')?.dataset.engineState==='available'`), 'Everything recovery');
  checks.push('Simulated unavailable engine leaves application search usable and recovers on retry');
  await click('[data-testid=tab-file]');
  await until(() => cdp.evaluate(`document.querySelectorAll('.file-result-row.kind-file').length===50`), 'file action results');
  const item = page.items.find(item => item.extension === 'txt') || page.items[0];
  const row = `.file-row-main[data-result-id='file:${item.id}']`;
  await cdp.evaluate(`document.querySelector(${JSON.stringify(row)}).closest('article').querySelector('button[aria-label^=复制路径]').click(); true`);
  await until(() => cdp.evaluate(`document.querySelector('.footer-status')?.textContent.includes('路径已复制')`), 'copy path action');
  assert.equal(powershell(`$text=Get-Clipboard -Raw; if ($text -eq ${literal(item.path)}) { 'MATCH' } else { 'MISMATCH' }`), 'MATCH');
  checks.push('Native clipboard contains the selected fixture path');
  const previousWindows = JSON.parse(powershell(`$shell=New-Object -ComObject Shell.Application; ConvertTo-Json -InputObject @($shell.Windows() | ForEach-Object { $_.HWND }) -Compress`) || '[]');
  await cdp.evaluate(`document.querySelector(${JSON.stringify(row)}).closest('article').querySelector('button[aria-label^=打开所在位置]').click(); true`);
  await until(() => cdp.evaluate(`document.querySelector('.footer-status')?.textContent.includes('已在资源管理器中定位')`), 'accepted native reveal');
  const reveal = await until(() => {
    const value = powershell(`$shell=New-Object -ComObject Shell.Application; $before=@(${previousWindows.join(',')}); $found=$false; foreach($window in $shell.Windows()){ try { if($window.Document.Folder.Self.Path -eq ${literal(item.parentPath)}) { $found=@($window.Document.SelectedItems() | ForEach-Object { $_.Path }) -contains ${literal(item.path)}; if($found -and $before -notcontains $window.HWND){$window.Quit()} } } catch {} }; if($found){'MATCH'}else{'MISMATCH'}`);
    return value === 'MATCH' && value;
  }, 'selected fixture in File Explorer');
  assert.equal(reveal, 'MATCH');
  checks.push('Native reveal selects the fixture file; only newly created Explorer windows are closed');
  const probe = await cdp.invoke('search_everything', { request: request('file', 0, 'name', `${token}-probe.exe`) });
  assert.equal(probe.total, 1);
  await setInput('[data-testid=search-input]', `${token}-probe.exe`);
  await until(() => cdp.evaluate(`document.querySelectorAll('.file-result-row').length===1`), 'synthetic executable result');
  await cdp.evaluate(`document.querySelector('.file-row-main').dispatchEvent(new MouseEvent('dblclick',{bubbles:true})); true`);
  await until(() => fs.readFileSync(receipt, 'utf8').includes('args=[]'), 'file open receipt');
  await until(async () => !(await targets()).some(item => item.url.includes('search.html')), 'close after file open');
  checks.push('Opening an indexed synthetic EXE uses backend-registered path and closes the window');
}
