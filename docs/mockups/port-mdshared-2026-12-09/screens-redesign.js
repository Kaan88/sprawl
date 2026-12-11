/* Screens: Advisor, Cleaners and Settings, as they are today and as proposed. */
'use strict';
(() => {
  const { ic, btn, dd, fld, chk, tog, chip, badge, dot, seg, menu, logo, titleBar, menuBar, header, tabRow, treePane, typesPane, legend, mapBar, mapBox, foot, TIP } = Mock;
  const p = String.raw;
  const wb = s => s.split('\\').join('\\<wbr>');
  const tagc = (t, col) => `<span class="tagc" style="color:var(--${col || 't2'})">${t}</span>`;
  const chrome = (tab, o = {}) => titleBar('[C:\\] - Sprawl') + menuBar() + header(o) + tabRow(tab, o);
  const treeBody = (o = {}) => `<div class="panes">${treePane(o)}${typesPane()}</div>${mapBar(0, o)}${mapBox(o.map || 'tilt', 254, legend() + (o.over || ''))}${foot(o.fl || TIP, '1,481,013 items &nbsp;|&nbsp; 801.5 GiB')}`;
  const lab = t => `<div class="lab" style="margin:12px 0 5px">${t}</div>`;
  const thumb = (top, h) => `<span class="sb-thumb" style="top:${top}px;height:${h}px"></span>`;

  // ───── findings (one example scan, used by every Advisor mockup) ─────
  const SAFE = [
    { t: 'Temporary files', o: 'Windows', p: p`C:\Users\Ada\AppData\Local\Temp`, r: 'Delete', s: '6.8 GiB', d: 'safe', k: 'Safe to delete' },
    { t: 'Windows Update downloads', o: 'Windows', p: p`C:\Windows\SoftwareDistribution\Download`, r: 'Delete', s: '4.2 GiB', d: 'safe', k: 'Safe to delete' },
    { t: 'Delivery Optimization cache', o: 'Windows', p: p`C:\Windows\ServiceProfiles\NetworkService\AppData\Local\Microsoft\Windows\DeliveryOptimization`, r: 'Delete', s: '3.1 GiB', d: 'safe', k: 'Safe to delete' },
    { t: 'Crash dumps', o: 'Windows', p: p`C:\Users\Ada\AppData\Local\CrashDumps`, r: 'Delete', s: '1.9 GiB', d: 'safe', k: 'Safe to delete' }];
  const SLOW = [
    { t: 'Docker Desktop virtual disk', o: 'Docker Desktop', p: p`C:\ProgramData\Docker\wsl\data\ext4.vhdx`, r: 'Shrink', s: 'about 7.6 GiB', d: 'slow', k: 'Shrunk in place: WSL is shut down first' },
    { t: 'npm cache', o: 'Node.js', p: p`C:\Users\Ada\AppData\Local\npm-cache`, r: 'Delete', s: '5.4 GiB', d: 'slow', k: 'Takes time to get back' },
    { t: 'NuGet package cache', o: '.NET', p: p`C:\Users\Ada\.nuget\packages`, r: 'Delete', s: '4.1 GiB', d: 'slow', k: 'Takes time to get back' },
    { t: 'Left behind by Autodesk Fusion 360', o: 'No longer installed', p: p`C:\Users\Ada\AppData\Local\Autodesk\webdeploy`, r: 'Delete', s: '5.2 GiB', d: 'slow', k: 'Your call', ai: 1 },
    { t: 'Left behind by Epic Games Launcher', o: 'No longer installed', p: p`C:\ProgramData\Epic\EpicGamesLauncher`, r: 'Delete', s: '2.0 GiB', d: 'slow', k: 'Your call' }];
  const OWN = [{ t: 'Downloads older than a year', o: 'You', p: p`C:\Users\Ada\Downloads`, r: 'To the bin', s: '14.2 GiB', d: 'own', k: 'Your own files' }];
  const ADMIN = [{ t: 'Previous Windows installation', o: 'Windows', p: p`C:\Windows.old`, r: 'Run a command', s: '23.6 GiB', d: 'slow', k: 'Takes time to get back' }];
  const SELF1 = [
    { t: 'Uninstall Cyberpunk 2077', o: 'Steam · not played for 14 months', p: p`C:\Games\Cyberpunk 2077`, r: 'Uninstall', s: '71.3 GiB', d: 'hint' },
    { t: 'Move Hades II to D:', o: 'Steam · D: has 1.2 TiB free', p: p`C:\Games\Hades II`, r: 'Move', s: '22.4 GiB', d: 'hint' }];
  const SELF2 = [
    { t: 'Turn off hibernation', o: 'Windows', p: p`C:\hiberfil.sys`, r: 'Run a command', s: '12.7 GiB', d: 'hint' },
    { t: 'Compress Microsoft Visual Studio', o: 'Tip', p: p`C:\Program Files\Microsoft Visual Studio`, r: 'How to', s: 'about 3.4 GiB', d: 'hint' },
    { t: 'Compress Autodesk', o: 'Tip', p: p`C:\Program Files\Autodesk`, r: 'How to', s: 'about 2.3 GiB', d: 'hint' },
    { t: 'Compress SOLIDWORKS Corp', o: 'Tip', p: p`C:\Program Files\SOLIDWORKS Corp`, r: 'How to', s: 'about 2.1 GiB', d: 'hint' }];

  // ════════════ ADVISOR, TODAY ════════════
  const oldRow = (f, c, open) => `<div class="fx" style="gap:0;align-items:flex-start"><span style="width:40px;padding-top:14px;display:flex;justify-content:center">${chk(c)}</span>
    <div class="gr"><div class="frow ${open ? 'sel' : ''}">${dot(f.d)}<span class="gr fxc" style="min-width:0"><span class="tt el">${f.t}</span><span class="st el">${f.k} · ${f.o} · ${f.p}</span></span>${f.ai ? tagc('AI', 'link') : ''}<span class="t3 s12 nw">${f.r}</span><span class="tn nw" style="width:104px;text-align:right">${f.s}</span></div>${open || ''}</div></div>`;
  Mock.screen('adv-now', { alt: 'Mockup of the Advisor tab as it is in Sprawl 1.0.16', render() {
    const det = `<div style="padding:8px 12px 10px;background:var(--rowopen);border-radius:0 0 6px 6px;margin-top:-4px;font-size:12.5px;line-height:1.5">
      <div class="t2">• The folder holds 41,206 files that no running program has open.<br>• Windows and applications make these again when they need them.</div>
      <div class="mono t2" style="margin:4px 0">${SAFE[0].p}</div>
      <div class="t3">Last change inside: 9 December 2026 (today), in chrome_installer.log. That is when a file was last written, not when it was last opened.</div>
      <div class="t2" style="margin:5px 0 7px">Sprawl does this for you: tick it and review the selection, or Clean up just this.</div>
      <div class="fx" style="flex-wrap:wrap;gap:6px">${btn('Clean up just this...', { k: 'sm' })}${btn('What is this?', { k: 'sm' })}${btn('Show the command', { k: 'sm' })}${btn('Show in tree', { k: 'sm' })}${btn('Show in Explorer', { k: 'sm' })}${btn('Keep it', { k: 'sm sub' })}${btn('Not now', { k: 'sm sub' })}</div></div>`;
    const html = chrome('Advisor', { nofilter: 0 }) + `<div class="pane" style="flex:1;margin:2px 20px 0">
      <div style="padding:12px 16px 0"><div class="fx s15"><span class="sb t0">54.5 GiB can be cleaned</span><span class="tf">·</span><span class="tg">16.0 GiB safe to delete</span><span class="tf">·</span><span>23.6 GiB more as administrator</span><span class="tf">·</span><span class="ta">14.2 GiB your own files</span>
          <span class="gr"></span>${btn('Full in about 41 days', { k: 'sm' })}${btn('Check again', { k: 'sm sub' })}</div>
        <div class="sbar" style="height:6px;margin:9px 0 10px"><i style="width:20.5%;background:var(--good)"></i><i style="width:31.1%;background:var(--warn)"></i><i style="width:18.2%;background:var(--alert)"></i></div>
        <div class="fx" style="gap:6px">${chip('Findings (14)', 'on')}${chip('Growth')}${chip('Remembered (5) · 2 to approve')}</div></div>
      <div class="fx" style="flex:1;min-height:0;align-items:stretch;gap:14px;padding:10px 16px 0">
        <div class="gr fxc" style="gap:6px;overflow:hidden;position:relative">
          <div class="fx" style="gap:6px"><span class="t3 s12">Sort</span>${chip('Recommended', 'on')}${chip('Size')}${chip('Risk')}${chip('Owner')}<span class="t3 s12" style="margin-left:10px">Show</span>${chip('All', 'on')}${chip('Can clean now')}${chip('My own files')}${chip('Compressed (2)')}<span class="gr"></span>${btn('Find duplicate files', { k: 'sm' })}</div>
          ${oldRow(SAFE[0], 'on', det)}${oldRow(SLOW[0], '')}${oldRow(SAFE[1], 'on')}
          <div class="gh"><span class="sb t0">Cleaners</span><span class="t2">Caches of 11 applications, 31.9 GiB (hide)</span></div>
          <div class="t3 s12" style="padding:0 12px">Caches, logs and crash reports the applications make again. Tick an application here for its caches and logs, or see each part in Cleaners.</div>
          ${thumb(40, 110)}
        </div>
        <div class="fxc" style="width:372px;gap:8px;overflow:hidden">
          <div class="fx"><span class="gr"></span><span class="t2 s12">Hide the AI</span></div>
          <div class="card" style="padding:10px 12px;background:var(--row)"><div class="fx">${btn('Ask Claude Code', { k: 'pri sm' })}<span class="t3 s12 gr el">Claude Code · your login</span><span class="t2 s12">Settings…</span></div>
            <div class="s12 t2" style="margin-top:7px">3 more findings &nbsp; 7 steps with tools<br><span class="t3">Tick them below or in the list (marked AI), then review the selection.</span></div></div>
          <div class="card" style="padding:10px 12px;background:var(--row)"><div class="sb t0">The AI suggests ticking 3 (9.5 GiB)</div><div class="s12 t3" style="margin:3px 0 7px">Old installers and a leftover folder nothing reads any more.</div><div class="fx">${btn('Tick all it suggested', { k: 'sm' })}${btn('Dismiss', { k: 'sm sub' })}</div></div>
          <div class="card gr" style="padding:10px 12px;background:var(--row)"><div class="fx"><span class="sb t0 gr">Ask your disk</span><span class="t2 s12">New chat</span></div>
            <div class="fx" style="flex-wrap:wrap;gap:6px;margin:8px 0">${chip('What is the biggest thing here?', 'wash')}${chip('What did I download and forget?', 'wash')}${chip('What grew lately, and why?', 'wash')}</div>
            <div class="fx">${fld('Ask about this scan', 252)}${btn('Ask', { k: 'sm' })}</div></div>
        </div></div>
      <div style="margin:8px 16px 12px;padding:10px 14px;border-radius:8px;background:var(--rowopen);border:1px solid var(--line1)">
        <div class="fx"><span class="s15 sb t0">2 ticked · 11.0 GiB</span>${btn('Review selection...', { k: 'pri' })}<span class="gr"></span><span class="t2 s12">Less ${ic('chevU', 'inl')}</span></div>
        <div class="fx" style="margin-top:8px;gap:6px">${btn('Tick the safe ones', { k: 'sm' })}${btn('Untick all', { k: 'sm' })}<span class="vsep" style="margin:0 6px"></span><span class="t2 s12">or tick enough for</span>${fld('20', 60, { s: 'height:26px' })}<span class="t2 s12">GB</span>${btn('Tick', { k: 'sm' })}<span class="gr"></span>${btn('Compare options for this goal', { k: 'sm' })}</div>
        <div class="t3 s12" style="margin-top:6px">On disk now 11.0 GiB · after about 0 · frees about 11.0 GiB &nbsp;&nbsp; Review what is ticked: nothing goes before you confirm. &nbsp;&nbsp;<span class="lnk">Save as a script instead...</span></div></div>
    </div><div style="height:10px;flex:none"></div>`;
    return { html, pins: [
      [330, 223, 'lost', 'Four totals in one line, each counted differently. "Can be cleaned" leaves out the administrator part and the cleaners; nothing says which number the ticks will reach.'],
      [300, 276, 'lost', 'Section chips, then Sort chips, then Show chips: three rows of pills that look alike but do different things (change the page, reorder, filter).'],
      [520, 420, 'lost', 'A row opens in place. Its details push the rest of the list down, and seven buttons of equal weight sit under it.'],
      [450, 610, 'lost', 'Eight kinds of group share this one scrolling list (findings, Cleaners, left behind, build outputs, do-it-yourself, worth knowing, unseen space, held back). With a row open, about two findings are visible.'],
      [1150, 320, 'lost', 'The AI shows up as a card, a suggestion card, a chat card, an "AI" mark on rows and a "What is this?" button. It takes a third of the width whether it is used or not.'],
      [240, 656, 'lost', 'The Cleaners tab is also a group here, with its own tick boxes. The same caches can be ticked in two places.'],
      [640, 742, 'lost', 'The bar changes shape with the state (nothing ticked, ticked, More/Less, review, running, result). The review of what will be deleted happens inside it, in a list 190 px high.'],
    ] };
  } });

  // ════════════ ADVISOR, PROPOSED ════════════
  const frow = (f, c, sel) => `<div class="frow flat ${sel ? 'sel' : ''}">${chk(c)}${dot(f.d)}<span class="gr fxc" style="min-width:0"><span class="tt el">${f.t}${f.ai ? ' &nbsp;' + tagc('AI', 'link') : ''}</span><span class="st el">${f.o} · ${f.p}</span></span>${tagc(f.r)}<span class="tn nw" style="width:100px;text-align:right">${f.s}</span></div>`;
  const ghead = (c, d, t, n, s, hint, open = 1) => `<div class="fx" style="height:34px;flex:none;padding:0 12px;background:var(--rowopen);border-bottom:1px solid var(--line1)">${ic(open ? 'chevD' : 'chevR', 't3')}${chk(c)}${d ? dot(d) : ''}<span class="sb t0 nw">${t}</span><span class="t3">${n}</span><span class="gr t3 s12 el">${hint || ''}</span><span class="sb tn nw">${s}</span></div>`;
  const rit = (label, n, s, o = {}) => `<div class="ri ${o.on ? 'on' : ''}" style="height:29px;font-size:13px;gap:9px">${o.d ? dot(o.d) : o.i ? ic(o.i, 't3') : '<span style="width:9px"></span>'}<span class="gr el">${label}</span><span class="t3 tn s12">${n == null ? '' : n}</span><span class="tn s12 t2 nw" style="min-width:58px;text-align:right">${s || ''}</span></div>`;
  const steps = now => `<span class="fx" style="gap:6px;flex:none">${['Pick', 'Review', 'Clean'].map((t, i) => `<span class="step ${i < now ? 'done' : i === now ? 'now' : ''}"><i>${i < now ? ic('check') : i + 1}</i>${t}</span>`).join('<span class="stepln"></span>')}</span>`;
  const advSummary = done => `<div style="padding:12px 16px 10px;border-bottom:1px solid var(--line1)">
    <div class="fx"><span class="s20 sb t0 tn">${done ? '30.9 GiB' : '54.5 GiB'}</span><span class="s15 t2">can ${done ? 'still ' : ''}be cleaned from C:</span><span class="gr"></span>
      <span class="fx tw2 s12" style="gap:5px">${ic('chart')}${done ? 'Full in about 53 days at this rate' : 'Full in about 41 days at this rate'}</span><span class="t3 s12">Checked ${done ? 'just now' : '2 minutes ago'}</span>${btn('Check again', { k: 'sm', i: 'refresh' })}</div>
    <div class="sbar tall" style="margin:9px 0 7px">${done ? '<i style="width:21.4%;background:var(--warn)"></i><i style="width:26.1%;background:var(--alert)"></i><i class="hatch" style="width:43.3%"></i>' : '<i style="width:20.5%;background:var(--good)"></i><i style="width:31.1%;background:var(--warn)"></i><i style="width:18.2%;background:var(--alert)"></i><i class="hatch" style="width:30.2%"></i>'}</div>
    <div class="fx s12 t2" style="gap:18px">${done ? '' : `<span class="fx" style="gap:6px">${dot('safe')}Safe to delete <b class="t0">16.0 GiB</b></span>`}<span class="fx" style="gap:6px">${dot('slow')}Takes time to get back <b class="t0">${done ? '16.7' : '24.3'} GiB</b></span><span class="fx" style="gap:6px">${dot('own')}Your own files <b class="t0">14.2 GiB</b></span><span class="fx" style="gap:6px"><span class="dot hatch" style="border-radius:2px"></span>As administrator <b class="t0">23.6 GiB</b> more</span>
      <span class="gr el t3" style="text-align:right;min-width:0">Not counted here: application caches (31.9 GiB, in Cleaners), build outputs (21.7 GiB)</span></div></div>`;
  const advRail = (on, done) => `<div class="rail" style="width:300px;flex:none;padding:10px 8px;border-right:1px solid var(--line1);overflow:hidden">
    <div class="lab" style="padding:2px 10px 4px">Sprawl can clean</div>
    ${rit('Everything', done ? 9 : 14, done ? '30.9 GiB' : '54.5 GiB', { on: on === 'all', i: 'list' })}${done ? '' : rit('Safe to delete', 4, '16.0 GiB', { d: 'safe' })}${rit('Takes time to get back', done ? 4 : 5, done ? '16.7 GiB' : '24.3 GiB', { d: 'slow' })}${rit('Your own files', 1, '14.2 GiB', { d: 'own' })}${rit('As administrator', 1, '23.6 GiB', { i: 'lock' })}${rit('Build outputs', 3, '21.7 GiB', { i: 'box' })}${rit('Application caches', 11, '31.9 GiB', { i: 'open' })}
    <div class="lab" style="padding:12px 10px 4px">Do it yourself</div>
    ${rit('Uninstall or move', 2, '93.7 GiB', { on: on === 'self', i: 'user' })}${rit('Commands and how-tos', 4, '20.5 GiB', { i: 'term' })}
    <div class="lab" style="padding:12px 10px 4px">Worth knowing</div>
    ${rit('Can\'t or shouldn\'t go', 2, '25.3 GiB', { on: on === 'know', i: 'info' })}${rit('Not seen by the scan', 1, '11.3 GiB', { i: 'eye' })}${rit('Held back by safety checks', 2, '', { i: 'shield' })}
    <span class="gr"></span><div class="sep"></div>
    ${rit('Growth', '', '+1.9 GiB a day', { i: 'chart' })}${rit('Remembered', '', '2 to approve', { i: 'clock' })}</div>`;
  const listHead = (t, extra = '') => `<div class="fx" style="height:40px;flex:none;padding:0 12px;border-bottom:1px solid var(--line1)"><span class="sb t0 s14">${t}</span><span class="gr"></span>${extra}</div>`;
  const pane2 = (on, body) => `<div class="fxc" style="width:396px;flex:none;border-left:1px solid var(--line1);min-height:0;overflow:hidden"><div class="fx" style="height:40px;flex:none;padding:0 12px;border-bottom:1px solid var(--line1)">${seg(['Details', ic('spark') + 'Ask the AI'], on, 'font-size:12.5px')}<span class="gr"></span><span class="t3 s12">Claude Code</span></div><div class="gr" style="padding:12px 14px;overflow:hidden;font-size:12.5px;line-height:1.5">${body}</div></div>`;
  const detDocker = `<div class="fx" style="align-items:flex-start"><span class="gr s15 sb t0">Docker Desktop virtual disk</span><span class="s15 sb tn nw">about 7.6 GiB</span></div>
    <div class="fx" style="gap:6px;margin:6px 0 2px">${tagc('Takes time to get back', 'warn')}${tagc('Shrink')}${tagc('Docker Desktop is open', 'alert')}</div>
    ${lab('What happens')}<div class="t1">The disk file is shrunk in place. Nothing inside it is deleted.</div>
    ${lab('Why Sprawl suggests it')}<div class="t2">• The file is 18.9 GiB; the data inside it uses 11.3 GiB.<br>• Docker never makes the file smaller by itself.</div>
    ${lab('Facts')}<div class="pg"><span>Where</span><span class="mono">${wb(SLOW[0].p)}</span><span>Last change</span><span>8 December 2026 (yesterday)</span><span>In use</span><span class="tw2">Open: Sprawl shuts WSL down first</span></div>
    <div class="fx" style="margin-top:12px;gap:6px">${btn('Shrink just this…', {})}${btn('Show in tree', { k: 'sm', i: 'list' })}${btn('Show in Explorer', { k: 'sm', i: 'open' })}</div>
    <div class="fx" style="margin-top:6px;gap:6px;flex-wrap:wrap">${btn('Show the command', { k: 'sub sm', i: 'term' })}${btn('Ask the AI about this', { k: 'sub sm', i: 'spark' })}</div>
    <div class="sep" style="margin:8px 0 8px"></div><div class="fx" style="gap:6px">${btn('Keep it', { k: 'sm' })}${btn('Not now (30 days)', { k: 'sm' })}${btn('I still use this', { k: 'sm' })}</div>`;
  const detSelf = `<div class="fx" style="align-items:flex-start"><span class="gr s15 sb t0">Uninstall Cyberpunk 2077</span><span class="s15 sb tn nw">71.3 GiB</span></div>
    <div class="fx" style="gap:6px;margin:6px 0 2px">${tagc('You do this')}${tagc('Uninstall')}</div>
    ${lab('Why Sprawl suggests it')}<div class="t2">• Steam last started it on 2 October 2025, 14 months ago.<br>• It is the largest single thing on C:, 8.9 % of what is used.<br>• Your saves are in Steam Cloud and are not touched.</div>
    ${lab('How to do it')}<div class="t1">1. Press <b>Open in Steam</b>.<br>2. Confirm in Steam.<br>3. Press <b>Check again</b> here: Sprawl looks for leftovers.</div>
    ${lab('Facts')}<div class="pg"><span>Where</span><span class="mono">${SELF1[0].p}</span><span>Last change</span><span>2 October 2025 (14 months ago)</span></div>
    <div class="fx" style="margin-top:9px;gap:6px;flex-wrap:wrap">${btn('Open in Steam…', { k: 'pri' })}${btn('Show in tree', { k: 'sm', i: 'list' })}</div>
    <div class="sep" style="margin:12px 0 8px"></div><div class="fx" style="gap:6px;flex-wrap:wrap">${btn('I still play this', { k: 'sm' })}${btn('Not now (30 days)', { k: 'sm' })}${btn('Leave Steam to me', { k: 'sm' })}</div>`;
  const detKnow = `<div class="fx" style="align-items:flex-start"><span class="gr s15 sb t0">pagefile.sys</span><span class="s15 sb tn nw">16.0 GiB</span></div>
    <div class="fx" style="gap:6px;margin:6px 0 2px">${tagc('Never', 'fail')}${tagc('Windows')}</div>
    ${lab('What it is')}<div class="t1">Windows' paging file: memory that is written to disk when RAM runs short. Windows sizes it itself.</div>
    ${lab('Why it is not offered')}<div class="t2">Deleting it is not possible while Windows runs, and turning it off makes programs fail when memory fills. Sprawl lists it so the 16.0 GiB is accounted for.</div>
    ${lab('Facts')}<div class="pg"><span>Where</span><span class="mono">C:\\pagefile.sys</span><span>Last change</span><span>9 December 2026 (today)</span><span>Owner</span><span>Windows</span></div>
    <div class="fx" style="margin-top:14px;gap:6px">${btn('Show in tree', { i: 'list' })}${btn('Ask the AI about this', { k: 'sub', i: 'spark' })}</div>`;
  const detAsk = `<div class="t3 s12">You</div><div class="wash" style="margin:3px 0 10px">What grew lately, and why?</div>
    <div class="t3 s12">Claude Code · 5 steps with tools</div>
    <div class="t1" style="margin:3px 0 4px">Since the scan of 14 November, C: grew by <b>52.6 GiB</b>. Three folders account for most of it:<br>• <span class="mono">${p`Users\Ada\Videos\2026`}</span> +18.2 GiB: 14 new recordings<br>• <span class="mono">${p`ProgramData\Docker`}</span> +9.7 GiB: the virtual disk only ever grows<br>• <span class="mono">${p`Users\Ada\AppData\Local\npm-cache`}</span> +3.9 GiB</div>
    <div class="t3 s12" style="font-style:italic">AI answers aren't checked the way Sprawl's findings are. Look before you rely on one.</div>
    <div class="wash good" style="margin:10px 0"><div class="sb t0">The AI suggests ticking 2 (13.0 GiB)</div><div class="t2">The Docker disk and the npm cache: both come back smaller.</div><div class="fx" style="margin-top:6px;gap:6px">${btn('Tick them', { k: 'sm pri' })}${btn('Show them in the list', { k: 'sm' })}${btn('Dismiss', { k: 'sm sub' })}</div></div>
    <div class="fx" style="flex-wrap:wrap;gap:6px;margin:8px 0 6px">${chip('Are my choices safe?', 'wash')}${chip('Which left-behind folders can go?', 'wash')}</div>
    <div class="fx">${fld('Ask about this scan', 286, { focus: 1 })}${btn('Ask', { k: 'pri' })}</div><div class="t3 s12" style="margin-top:4px">Enter asks. The provider receives file and folder paths.</div>`;
  const actBar = (mode, o = {}) => {
    if (mode === 'run') return `<div class="fx" style="height:62px;flex:none;padding:0 16px;border-top:1px solid var(--line1);background:var(--rowopen);gap:16px">${steps(2)}<span class="vsep" style="margin:14px 0"></span><span class="ring"></span><span><span class="sb t0 s14">Cleaning up… 15.8 GiB freed so far</span><br><span class="t3 s12">4 of 6 done · shrinking the Docker disk · you can keep using Sprawl meanwhile</span></span><span class="gr dbar"><i style="width:62%"></i></span>${btn('Stop after this item', {})}</div>`;
    if (mode === 'done') return `<div class="fx" style="height:62px;flex:none;padding:0 16px;border-top:1px solid var(--line1);background:color-mix(in srgb,var(--good) 13%,var(--card));gap:14px"><span class="tg">${ic('check')}</span><span><span class="sb t0 s14">Freed 23.6 GiB from 5 items. 14.2 GiB (1 item) sent to the Recycle Bin.</span><br><span class="t2 s12">C: now has 151.2 GiB free. The tree, the map and this list are updated.</span></span><span class="gr"></span>${btn('See what was removed', {})}${btn('Copy summary', { i: 'copy' })}${btn('Empty the Recycle Bin…', {})}${btn('Done', { k: 'pri', w: 84 })}</div>`;
    const n = o.n == null ? 6 : o.n;
    return `<div class="fx" style="height:62px;flex:none;padding:0 16px;border-top:1px solid var(--line1);background:var(--rowopen);gap:10px">${steps(0)}<span class="vsep" style="margin:14px 2px"></span>
      <span class="gr" style="min-width:0">${n ? `<span class="sb t0 s15 el" style="display:block">${n} ticked · ${o.size || '37.8 GiB'}</span><span class="t3 s12 el" style="display:block">${o.sub || 'frees 23.6 GiB now, 14.2 GiB more once the bin is emptied'}</span>` : `<span class="sb t0 s15 el" style="display:block">Nothing ticked</span><span class="t3 s12 el" style="display:block">Tick what should go. Nothing is removed before you review it and confirm.</span>`}</span>
      ${btn(o.safe || 'Tick the safe ones · 16.0 GiB', {})}${n ? btn('Untick all', { k: 'sub' }) : ''}${o.nogoal ? '' : `<span class="vsep" style="margin:16px 2px"></span><span class="t2 s12 nw">Free at least</span>${fld('20', 54, { val: 1 })}<span class="t2 s12">GB</span>${btn('Tick', {})}`}${o.extra || ''}<span class="vsep" style="margin:16px 2px"></span>${btn(n ? `Review ${n} ${o.noun || 'items'}…` : 'Review…', { k: 'pri lg' + (n ? '' : ' off') })}</div>`;
  };
  const advFrame = (inner, bar) => `<div class="pane" style="flex:1;margin:2px 20px 0">${inner}${bar}</div><div style="height:10px;flex:none"></div>`;
  const advList = st => {
    if (st === 'self') return listHead('Uninstall or move', dd('Sort: Size', 130)) + `<div class="s12 t3" style="padding:8px 12px;border-bottom:1px solid var(--line1)">Sprawl doesn't run these. Each says how, and the size is what it would win back. Nothing here has a tick box.</div>` + SELF1.map((f, i) => frow(f, 'lock', i === 0)).join('') +
      ghead('', '', 'Commands and how-tos', 4, 'about 20.5 GiB', 'also in this section', 1).replace(chk(''), '') + SELF2.map(f => frow(f, 'lock')).join('');
    if (st === 'know') return listHead('Can\'t or shouldn\'t go') + `<div class="s12 t3" style="padding:8px 12px;border-bottom:1px solid var(--line1)">Nothing to do here, or nothing safe to do. Listed so the space is accounted for.</div>` +
      frow({ t: 'pagefile.sys', o: 'Windows', p: 'C:\\pagefile.sys', r: 'Never', s: '16.0 GiB', d: 'never' }, 'lock', 1) + frow({ t: 'System Restore points', o: 'Windows', p: p`C:\System Volume Information`, r: 'Look first', s: 'about 9.3 GiB', d: 'never' }, 'lock') +
      ghead('', '', 'Not seen by the scan', 1, '11.3 GiB', 'used on the drive, in no folder Sprawl could read', 1).replace(chk(''), '') + frow({ t: '11.3 GiB used on the drive that the scan can\'t see', o: 'File system', p: 'shadow copies 9.3 GiB · file table 1.4 GiB · other 0.6 GiB', r: 'Details', s: '11.3 GiB', d: 'hint' }, 'lock') +
      ghead('', '', 'Held back by safety checks', 2, '', 'found, but not offered', 1).replace(chk(''), '') + frow({ t: 'Old Outlook data file', o: 'Not offered: it holds your mail', p: p`C:\Users\Ada\Documents\Outlook Files\archive-2019.pst`, r: 'Held back', s: '6.1 GiB', d: 'never' }, 'lock') + frow({ t: 'Photos library cache', o: 'Not offered: the folder also holds originals', p: p`C:\Users\Ada\Pictures\Lightroom\Previews.lrdata`, r: 'Held back', s: '3.4 GiB', d: 'never' }, 'lock');
    if (st === 'done') return listHead('Everything Sprawl can clean', dd('Sort: Recommended', 172) + btn('Find duplicate files', {})) + ghead('', 'slow', 'Takes time to get back', 4, '16.7 GiB', 'you can get these again, by a download or a rebuild') + SLOW.slice(1).map(f => frow(f, '')).join('') +
      ghead('', 'own', 'Your own files', 1, '14.2 GiB', 'in the Recycle Bin until it is emptied', 0).replace(chk(''), '') + ghead('lock', 'slow', 'As administrator', 1, '23.6 GiB', 'restart Sprawl as administrator to tick it') + frow(ADMIN[0], 'lock') + ghead('', '', 'Build outputs of projects you are working on', 3, '21.7 GiB', 'never ticked for you', 0) + ghead('', '', 'Application caches', 11, '31.9 GiB', 'opens the Cleaners tab', 0).replace(chk(''), ic('open', 'tl'));
    return listHead('Everything Sprawl can clean', dd('Sort: Recommended', 172) + btn('Find duplicate files', {})) + ghead('on', 'safe', 'Safe to delete', 4, '16.0 GiB', 'comes back by itself, or is not needed again') + SAFE.map(f => frow(f, 'on')).join('') +
      ghead('mix', 'slow', 'Takes time to get back', 5, '24.3 GiB', 'you can get these again, by a download or a rebuild') + SLOW.map((f, i) => frow(f, i === 0 ? 'on' : '', i === 0 && st !== 'ask')).join('') +
      ghead('on', 'own', 'Your own files', 1, '14.2 GiB', 'go to the Recycle Bin, never deleted for good') + frow(OWN[0], 'on');
  };
  const reviewSheet = `<div class="scrim"></div><div class="dlg" style="left:230px;top:84px;width:900px;height:700px">
    <div class="fx" style="padding:16px 22px 12px;gap:16px"><span class="gr s17 sb t0">Clean up 6 items, about 37.8 GiB?</span>${steps(1)}</div>
    <div style="padding:0 22px"><div class="fx s12 t2"><span>Free on C: now <b class="t0">127.6 GiB</b></span><span class="gr dbar" style="height:10px;border-radius:5px;display:flex"><i style="width:13.7%;border-radius:5px 0 0 5px;background:var(--t3)"></i><i style="width:2.5%;border-radius:0;background:var(--good)"></i><i class="hatch" style="width:1.5%;border-radius:0"></i></span><span>after <b class="t0">151.2 GiB</b>, and <b class="t0">165.4 GiB</b> once the Recycle Bin is emptied</span></div></div>
    <div class="gr" style="margin:12px 22px 0;border:1px solid var(--line1);border-radius:8px;overflow:hidden;position:relative">
      <div class="fx" style="height:32px;padding:0 12px;background:color-mix(in srgb,var(--fail) 14%,transparent)"><span class="sb tx">Deleted for good</span><span class="t2">4 items · not sent to the Recycle Bin</span><span class="gr"></span><span class="sb tn">16.0 GiB</span></div>
      ${SAFE.map(f => `<div class="frow flat" style="min-height:38px">${dot('safe')}<span class="gr fxc" style="min-width:0"><span class="tt el">${f.t}</span><span class="st el">Safe to delete · ${f.p}</span></span><span class="tn nw">${f.s}</span></div>`).join('')}
      <div class="fx" style="height:32px;padding:0 12px;background:var(--rowopen)"><span class="sb t0">Virtual disk shrunk</span><span class="t2">1 item · nothing inside it deleted</span><span class="gr"></span><span class="sb tn">about 7.6 GiB</span></div>
      <div class="frow flat" style="min-height:38px">${dot('slow')}<span class="gr fxc" style="min-width:0"><span class="tt el">Docker Desktop virtual disk</span><span class="st el">runs: <span class="mono">wsl --shutdown</span>, then <span class="mono">diskpart</span> compact vdisk · ${SLOW[0].p}</span></span><span class="tn nw">about 7.6 GiB</span></div>
      <div class="fx" style="height:32px;padding:0 12px;background:var(--rowopen)"><span class="sb t0">To the Recycle Bin</span><span class="t2">1 item · you can put it back</span><span class="gr"></span><span class="sb tn">14.2 GiB</span></div>
      <div class="frow flat" style="min-height:38px">${dot('own')}<span class="gr fxc" style="min-width:0"><span class="tt el">Downloads older than a year</span><span class="st el">Your own files · 312 files · ${OWN[0].p}</span></span><span class="lnk s12">Show the 312 files</span><span class="tn nw" style="width:70px;text-align:right">14.2 GiB</span></div>
      <div class="fx" style="height:32px;padding:0 12px;background:var(--rowopen)"><span class="sb t0">Kept, because you chose to keep them</span><span class="t2">2 items</span><span class="gr"></span><span class="lnk s12">Show</span></div>
    </div>
    <div style="padding:10px 22px 0"><div class="wash warn fx s12">${ic('warn', 'tw2')}<span class="gr">Docker Desktop is open. Sprawl shuts WSL down before it shrinks the disk: stop your containers first.</span>${btn('Check again', { k: 'sm' })}</div>
      <div class="fx" style="margin-top:9px">${chk('on')}<span>These are my own files and I want them gone (to the Recycle Bin)</span></div></div>
    <div class="fx" style="padding:14px 22px 18px;gap:10px">${btn('Back', { w: 90 })}<span class="lnk s12">Save as a script instead…</span><span class="gr"></span><span class="t3 s12">Nothing has been removed yet.</span>${btn('Delete 4 for good, shrink 1, recycle 1', { k: 'danger lg' })}</div></div>`;
  const runPane = `<div class="s15 sb t0">Cleaning up</div><div class="t3" style="margin:2px 0 10px">6 items · started 14:02:11</div>
    ${[['Temporary files', 'Freed 6.8 GiB', 'tg', 'check'], ['Windows Update downloads', 'Freed 4.2 GiB', 'tg', 'check'], ['Delivery Optimization cache', 'Freed 3.1 GiB', 'tg', 'check'], ['Crash dumps', 'Left alone: 1 file in use, 1.7 GiB freed', 'tw2', 'warn'], ['Docker Desktop virtual disk', 'Shrinking… 38 %', 't1', ''], ['Downloads older than a year', 'Waiting', 't3', '']]
      .map(([t, s, c, i]) => `<div class="fx" style="height:38px;border-bottom:1px solid var(--line1)">${i ? `<span class="${c}">${ic(i)}</span>` : s === 'Waiting' ? '<span style="width:16px"></span>' : '<span class="ring"></span>'}<span class="gr el t0">${t}</span><span class="${c} s12 nw">${s}</span></div>`).join('')}
    <div class="t3 s12" style="margin-top:12px">Stop ends it after the item it is on. What is already removed stays removed.</div>`;
  const donePane = `<div class="s15 sb t0">What was removed</div><div class="t3" style="margin:2px 0 10px">Finished 14:05:48 · 3 min 37 s</div>
    <div class="pg" style="grid-template-columns:1fr auto"><span class="t1">Deleted for good</span><span class="tn">4 items · 15.8 GiB</span><span class="t1">Virtual disk shrunk</span><span class="tn">1 item · 7.8 GiB</span><span class="t1">To the Recycle Bin</span><span class="tn">1 item · 14.2 GiB</span><span class="tw2">Left alone</span><span class="tn tw2">1 file · 0.2 GiB</span></div>
    <div class="wash warn" style="margin:12px 0"><b class="t0">Left alone:</b> <span class="mono">${p`CrashDumps\steamwebhelper.dmp`}</span> is open in Steam. Close Steam and check again.</div>
    ${lab('Keep it from coming back')}<div class="t2">• Docker: set a disk size limit in Docker Desktop &gt; Resources.<br>• Temporary files: turn on Storage Sense in Windows Settings.</div>
    <div class="fx" style="margin-top:14px;gap:6px;flex-wrap:wrap">${btn('Find more with the AI', { i: 'spark' })}${btn('Open the Recycle Bin', {})}</div>`;
  const advBody = st => {
    const cols = (rail, list, right) => `<div class="fx" style="flex:1;min-height:0;align-items:stretch;gap:0">${rail}<div class="gr fxc" style="overflow:hidden;position:relative;${st === 'run' ? 'opacity:.55' : ''}">${list}${st === 'all' || st === 'ask' || st === 'review' ? thumb(46, 150) : ''}</div>${right}</div>`;
    if (st === 'self') return advFrame(advSummary() + cols(advRail('self'), advList('self'), pane2(0, detSelf)), actBar('pick', { n: 0 }));
    if (st === 'know') return advFrame(advSummary() + cols(advRail('know'), advList('know'), pane2(0, detKnow)), actBar('pick', { n: 0 }));
    if (st === 'ask') return advFrame(advSummary() + cols(advRail('all'), advList('ask'), pane2(1, detAsk)), actBar('pick'));
    if (st === 'run') return advFrame(advSummary() + cols(advRail('all'), advList('all'), pane2(0, runPane)), actBar('run'));
    if (st === 'done') return advFrame(advSummary(1) + cols(advRail('all', 1), advList('done'), pane2(0, donePane)), actBar('done'));
    return advFrame(advSummary() + cols(advRail('all'), advList('all'), pane2(0, detDocker)), actBar('pick'));
  };
  Mock.screen('adv-new', { alt: 'Mockup of the proposed Advisor tab',
    states: [['all', 'Pick'], ['self', 'Do it yourself'], ['know', 'Worth knowing'], ['ask', 'Ask the AI'], ['review', 'Review'], ['run', 'Cleaning'], ['done', 'Result']],
    render(st) {
      const html = chrome('Advisor') + advBody(st === 'review' ? 'all' : st) + (st === 'review' ? reviewSheet : '');
      const P = {
        all: [[180, 265, 'ok', 'One total, one bar, one legend. Each number says what it counts, and what is left out is named. Toolkit: <code>controls::stackbar</code> with its legend.'],
          [151, 426, 'ok', 'The rail is the table of contents: every kind of finding with its count and size, grouped by who does the work. It replaces the section chips, the Show chips and the eight group headers. Toolkit: <code>rail</code>.'],
          [560, 388, 'ok', 'Groups are by what cleaning costs you, with a tick box for the whole group. Toolkit: <code>sections</code> (sticky headings) over <code>rows</code>, <code>check</code> with its mixed state.'],
          [735, 609, 'ok', 'Picking a row no longer opens it in place: the list keeps its shape and the details show at the right.'],
          [1140, 312, 'ok', 'One pane for the picked finding: what happens, why, facts, then actions in order of weight. Toolkit: <code>propgrid</code>, <code>controls::button</code>.'],
          [1040, 355, 'ok', 'The AI is the second tab of this pane, and "Ask the AI about this" sends the picked finding there. No AI column, card or strip elsewhere.'],
          [110, 796, 'ok', 'The bar keeps one shape through Pick, Review and Clean, and the steps say where you are. Toolkit: <code>stepper</code>.'],
          [1250, 796, 'own', 'One primary button. It names the count and opens the review as a sheet over the window.']],
        self: [[165, 541, 'ok', 'Things Sprawl doesn\'t run have their own place, so a tip is never mistaken for something a tick will clean.'],
          [316, 388, 'ok', 'No tick boxes here: the lock mark and the hint say why.'],
          [1140, 420, 'ok', 'The pane leads with how to do it and one primary action. Afterwards "Check again" looks for what the uninstaller left.'],
          [520, 796, 'ok', 'The bar stays, with nothing ticked.']],
        know: [[170, 625, 'ok', 'Space that can\'t go, space the scan can\'t see and what the safety checks held back sit together: all "why is this not offered".'],
          [1140, 390, 'ok', 'The pane explains why, in the same layout as a finding.']],
        ask: [[1140, 330, 'ok', 'The chat is a feed in the pane. Toolkit: <code>feed::Feed</code> with <code>seltext::rich</code> for markdown, <code>textarea</code> for the box.'],
          [1296, 611, 'ok', 'A suggestion ticks rows in the list at the left; it can\'t clean by itself.']],
        review: [[680, 104, 'ok', 'The review is a sheet with room for every item, in place of a 190 px list inside the bar. Toolkit: <code>overlay::Sheet</code>.'],
          [680, 149, 'ok', 'Free space before and after, with the Recycle Bin part shown apart: it frees nothing until the bin is emptied.'],
          [500, 200, 'own', 'Grouped by what happens to the item, the most final first. These groups and their words are today\'s, kept.'],
          [985, 713, 'own', 'The button names the action, in danger red when something is deleted for good. Kept from today.']],
        run: [[582, 808, 'ok', 'Same bar, third step. Progress and Stop are where the Review button was.'], [1140, 380, 'ok', 'Per-item state in the pane; the list is dimmed while it runs.']],
        done: [[520, 796, 'ok', 'The result takes the bar\'s place and says what was freed and what only went to the bin.'], [1140, 380, 'ok', 'What was removed, what was left alone and why, and how to keep it from coming back.'], [180, 265, 'ok', 'The summary is already recounted.']],
      };
      return { html, pins: P[st] || [] };
    } });

  // ════════════ CLEANERS ════════════
  const APPS = [
    ['Browsers', '4.1 GiB', [['Firefox', '789.6 MiB', '3 parts · 3 ticked', 'on', 1], ['Google Chrome', '2.6 GiB', '4 parts · 2 ticked', 'mix'], ['Microsoft Edge', '0.7 GiB', '4 parts', '']]],
    ['Chat', '2.3 GiB', [['Discord', '1.4 GiB', '3 parts', ''], ['Slack', '0.9 GiB', '2 parts', '']]],
    ['Developer tools', '19.1 GiB', [['Package caches (npm, pip, Cargo)', '9.8 GiB', '5 parts', ''], ['Visual Studio', '9.3 GiB', '4 parts', '']]],
    ['Windows', '2.1 GiB', [['Windows', '2.1 GiB', '3 parts', '']]],
  ];
  const FFPARTS = [['Cache', 'Safe to delete · comes back as you browse', '612.4 MiB', 'safe', 'on', 1], ['Crash reports', 'Safe to delete', '141.0 MiB', 'safe', 'on'], ['Startup cache', 'Safe to delete · Firefox is open: close it first', '36.2 MiB', 'safe', 'on']];
  Mock.screen('cl-now', { alt: 'Mockup of the Cleaners tab as it is in Sprawl 1.0.16', render() {
    const appRow = ([n, s, sub, c, open]) => `<div class="fx" style="gap:10px"><span style="width:30px;display:flex;justify-content:center">${chk(c)}</span><div class="frow gr">${ic(open ? 'chevD' : 'chevR', 't3')}<span class="gr fxc"><span class="tt">${n}</span><span class="st">${sub}</span></span><span class="tn">${s}</span></div></div>`;
    const part = ([t, sub, s, d, c]) => `<div class="fx" style="gap:10px;padding-left:40px"><span style="width:30px;display:flex;justify-content:center">${chk(c)}</span><div class="frow gr" style="min-height:40px">${dot(d)}<span class="gr fxc"><span class="tt">${t}</span><span class="st">${sub}</span></span><span class="tn">${s}</span></div></div>`;
    const html = chrome('Cleaners') + `<div class="pane" style="flex:1;margin:2px 20px 0">
      <div class="fx" style="padding:12px 16px 6px;align-items:flex-start"><span class="gr"><span class="s15"><b class="t0">31.9 GiB</b> in 11 applications</span><br><span class="s12 t3">Checked 5 minutes ago · 12 folders read · 1 couldn't be opened · 2 large ones left out (scan C: for them) &nbsp;<span class="lnk">Details</span></span></span>${btn('Check again', { k: 'sm' })}</div>
      <div class="fx" style="flex:1;min-height:0;align-items:stretch;gap:14px;padding:4px 16px 0">
        <div class="gr fxc" style="gap:5px;overflow:hidden;position:relative">${btn('Tick my usual ones', { k: 'sm', s: 'align-self:flex-start' })}
          <div class="sb s12 t2">Browsers</div>${appRow(APPS[0][2][0])}${FFPARTS.map(part).join('')}${appRow(APPS[0][2][1])}${appRow(APPS[0][2][2])}
          <div class="sb s12 t2">Chat</div>${appRow(APPS[1][2][0])}${appRow(APPS[1][2][1])}<div class="sb s12 t2">Games</div>${thumb(30, 120)}</div>
        <div class="fxc" style="width:330px;gap:8px"><div class="card" style="padding:12px 14px;background:var(--row);font-size:12.5px;line-height:1.5"><div class="fx"><span class="gr s14 sb t0">Cache</span><span class="sb">612.4 MiB</span></div><div class="t3">Firefox · Safe to delete</div>
          <div class="sb t2" style="margin-top:8px">What it is</div>Copies of pages and pictures Firefox keeps to load them faster.<div class="sb t2" style="margin-top:6px">If it goes</div>Sites load a little slower the first time. You stay signed in.<div class="sb t2" style="margin-top:6px">Where</div><span class="mono">${wb(p`C:\Users\Ada\AppData\Local\Mozilla\Firefox\Profiles\*\cache2`)}</span>
          <div class="sb t2" style="margin-top:6px">Keeps</div>What changed in the last 7 days stays. <span class="lnk">Keep more days</span><div class="fx" style="margin-top:9px;gap:6px">${btn('Show the biggest files', { k: 'sm' })}${btn('?', { k: 'sm' })}</div></div></div>
        <div class="fxc" style="width:360px;gap:8px"><div class="fx"><span class="gr"></span><span class="t2 s12">Hide the AI, show the details</span></div>
          <div class="card" style="padding:10px 12px;background:var(--row)"><div class="sb t0">The AI suggests ticking 4 parts (2.2 GiB)</div><div class="fx" style="margin-top:7px;gap:6px">${btn('Tick them', { k: 'sm' })}${btn('Not these', { k: 'sm sub' })}</div></div>
          <div class="card gr" style="padding:10px 12px;background:var(--row)"><div class="fx"><span class="sb t0 gr">Ask the AI about cleaning</span><span class="t2 s12">New chat</span></div><div class="fx" style="flex-wrap:wrap;gap:6px;margin:8px 0">${chip('Suggest what to clean', 'wash')}${chip('Which of these come back by themselves?', 'wash')}${chip('Is anything here risky to clean?', 'wash')}</div><div class="fx">${fld('Ask about this scan', 240)}${btn('Ask', { k: 'sm' })}</div></div></div></div>
      <div style="margin:8px 16px 12px;padding:10px 14px;border-radius:8px;background:var(--rowopen);border:1px solid var(--line1)"><div class="fx"><span class="s15 sb t0">5 ticked · 1.4 GiB</span>${btn('Review selection...', { k: 'pri' })}${btn('Preview', {})}<span class="gr"></span><span class="t2 s12">More ${ic('chevD', 'inl')}</span></div></div>
    </div><div style="height:10px;flex:none"></div>`;
    return { html, pins: [
      [115, 319, 'lost', 'Group headings are plain text between cards, so the list reads as one long run. There is no way to see only one kind, or how much each kind holds.'],
      [300, 370, 'lost', 'Applications and their parts are both cards with tick boxes. A part looks like another application, only indented.'],
      [820, 330, 'lost', 'The details column is fixed at 340 px and, in a narrower window, is replaced by the AI column.'],
      [1150, 300, 'lost', 'A third column for the AI, as in the Advisor. Three columns leave the list about 560 px.'],
      [420, 640, 'lost', 'Unknown applications, AI proposals, community cleaners and Privacy are more cards at the end of the same list, below everything else.'],
      [420, 790, 'lost', 'The same bar as the Advisor, in a different fold state, with Preview added here only.'],
    ] };
  } });
  const clSummary = `<div style="padding:12px 16px 10px;border-bottom:1px solid var(--line1)">
    <div class="fx"><span class="s20 sb t0 tn">31.9 GiB</span><span class="s15 t2">in 11 applications' caches, logs and crash reports</span><span class="gr"></span><span class="t3 s12">Checked 5 minutes ago · 12 folders read · 2 large ones left out &nbsp;<span class="lnk">Details</span></span>${btn('Check again', { k: 'sm', i: 'refresh' })}</div>
    <div class="sbar tall" style="margin:9px 0 7px"><i style="width:59.9%;background:#7A6FE8"></i><i style="width:12.9%;background:#1E8FE0"></i><i style="width:10.3%;background:#8A8F9C"></i><i style="width:7.2%;background:#19B8A6"></i><i style="width:6.6%;background:#2FB344"></i><i style="width:1.9%;background:#D4D41A"></i><i style="width:1.2%;background:#E01FA8"></i></div>
    <div class="fx s12 t2" style="gap:16px">${[['#7A6FE8', 'Developer tools', '19.1'], ['#1E8FE0', 'Browsers', '4.1'], ['#8A8F9C', 'Other', '3.3'], ['#19B8A6', 'Chat', '2.3'], ['#2FB344', 'Windows', '2.1'], ['#D4D41A', 'Games', '0.6'], ['#E01FA8', 'Media', '0.4']].map(([c, t, s]) => `<span class="fx" style="gap:6px"><i class="sw12" style="background:${c}"></i>${t} <b class="t0">${s} GiB</b></span>`).join('')}</div></div>`;
  const clRail = on => `<div class="rail" style="width:300px;flex:none;padding:10px 8px;border-right:1px solid var(--line1);overflow:hidden">
    <div class="lab" style="padding:2px 10px 4px">Applications</div>
    ${rit('All', 11, '31.9 GiB', { on: on === 'all', i: 'list' })}${[['Browsers', 3, '4.1 GiB'], ['Chat', 2, '2.3 GiB'], ['Games', 1, '0.6 GiB'], ['Media', 1, '0.4 GiB'], ['Developer tools', 2, '19.1 GiB'], ['Windows', 1, '2.1 GiB'], ['Other', 1, '3.3 GiB']].map(r => rit(...r)).join('')}
    <div class="lab" style="padding:12px 10px 4px">Privacy</div>
    ${rit('Browser history and cookies', 3, 'profiles', { on: on === 'priv', d: 'priv' })}${rit('Explorer\'s recent lists', 4, 'lists', { d: 'priv' })}
    <div class="lab" style="padding:12px 10px 4px">Where cleaners come from</div>
    ${rit('Built in', 86, '', { i: 'shield' })}${rit('Community', '', 'Off', { on: on === 'src', i: 'data' })}${rit('Proposed by the AI', 2, 'to approve', { i: 'spark' })}${rit('Unknown applications', 3, '4.4 GiB', { i: 'q' })}</div>`;
  const clApp = ([n, s, sub, c, open], sel) => `<div class="frow flat ${sel ? 'sel' : ''}" style="min-height:40px">${ic(open ? 'chevD' : 'chevR', 't3')}${chk(c)}<span class="gr tt el">${n}</span><span class="st nw" style="width:150px">${sub}</span><span class="tn nw" style="width:90px;text-align:right">${s}</span></div>`;
  const clPart = ([t, sub, s, d, c, sel]) => `<div class="frow flat ${sel ? 'sel' : ''}" style="min-height:36px;padding-left:44px">${chk(c)}${dot(d)}<span class="tt nw" style="width:150px">${t}</span><span class="gr st el">${sub}</span><span class="tn nw" style="width:90px;text-align:right">${s}</span></div>`;
  const clHead = (t, s) => `<div class="fx" style="height:30px;flex:none;padding:0 12px;background:var(--rowopen);border-bottom:1px solid var(--line1)"><span class="lab">${t}</span><span class="gr"></span><span class="sb tn s12">${s}</span></div>`;
  const clDet = `<div class="fx" style="align-items:flex-start"><span class="gr s15 sb t0">Firefox · Cache</span><span class="s15 sb tn nw">612.4 MiB</span></div>
    <div class="fx" style="gap:6px;margin:6px 0 2px">${tagc('Safe to delete', 'good')}${tagc('Comes back by itself')}${tagc('Firefox is open', 'alert')}</div>
    ${lab('What it is')}<div class="t1">Copies of pages and pictures Firefox keeps to load them faster.</div>
    ${lab('If it goes')}<div class="t1">Sites load a little slower the first time. You stay signed in, and history and bookmarks are not touched.</div>
    ${lab('Facts')}<div class="pg"><span>Where</span><span class="mono">${wb(p`C:\Users\Ada\AppData\Local\Mozilla\Firefox\Profiles\*\cache2`)}<br><span class="t3" style="font-family:inherit">and 1 more place</span></span><span>In use</span><span class="tw2">Open: close Firefox first</span><span>Keeps</span><span>The last 7 days · <span class="lnk">Keep more days</span></span><span>From</span><span>Sprawl's built-in cleaners · <span class="lnk">Show the definition</span></span></div>
    <div class="fx" style="margin-top:10px;gap:6px;flex-wrap:wrap">${btn('Show the biggest files', { i: 'list' })}${btn('Show in Explorer', { i: 'open' })}</div>
    <div class="fx" style="margin-top:6px;gap:6px">${btn('Ask the AI: what happens if I clean this?', { k: 'sub sm', i: 'spark' })}</div>`;
  const clList = st => {
    if (st === 'priv') return listHead('Browser history and cookies') + `<div class="wash warn s12" style="margin:8px 12px;line-height:1.5"><b class="t0">These free almost no space.</b> Cookies, history and what forms remember, by browser profile. Each is ticked on its own, nothing here is ticked for you, and they are deleted without the Recycle Bin.</div>` +
      clHead('Firefox · default-release', '3 parts') + [['Cookies', 'Privacy · signs you out of every site', '1,204 values', 'priv', ''], ['Browsing history', 'Privacy · the address bar forgets your visits', '18,422 values', 'priv', '', 1], ['Saved form entries', 'Privacy · names and addresses typed into forms', '311 values', 'priv', '']].map(clPart).join('') +
      clHead('Google Chrome · Profile 1', '3 parts') + [['Cookies', 'Privacy · signs you out of every site', '2,870 values', 'priv', 'on'], ['Browsing history', 'Privacy · the address bar forgets your visits', '41,090 values', 'priv', ''], ['Saved form entries', 'Privacy · names and addresses typed into forms', '522 values', 'priv', '']].map(clPart).join('') +
      clHead('Microsoft Edge · Default', '3 parts') + [['Cookies', 'Privacy · Edge is open: close it first', '964 values', 'priv', '']].map(clPart).join('') + `<div class="t3 s12" style="padding:5px 12px 0">2 held back by Sprawl's checks</div>`;
    if (st === 'src') return listHead('Community cleaners', btn('Fetch now', { k: 'sm' })) + `<div class="s12 t2" style="padding:10px 12px;line-height:1.5;border-bottom:1px solid var(--line1)">Off: winapp2.ini and BleachBit's cleaners are neither fetched nor shown. When on, they are fetched from GitHub every 7 days, and each one is used only after you press <b>Use this cleaner</b>.</div>
      <div class="srow"><div class="sl">Fetch community cleaners<div class="sh">Also in Settings &gt; AI and connections &gt; Offline and downloads</div></div>${tog(0)}</div><div class="srow"><div class="sl">Fetch every</div>${fld('7', 60, { val: 1 })}<span class="t3 s12">days</span></div>
      <div class="srow"><div class="sl">Entries left out<div class="sh">Cleaners Sprawl refuses: they touch folders on the never list</div></div>${btn('Show the 14 entries', { k: 'sm' })}</div>`;
    return listHead('All applications', btn('Tick my usual ones', { k: 'sm' }) + dd('Sort: By kind', 150)) + APPS.map(([g, s, apps], gi) => clHead(g, s) + apps.map(a => clApp(a) + (a[4] ? FFPARTS.map(clPart).join('') : '')).join('')).join('');
  };
  const clBody = st => `<div class="pane" style="flex:1;margin:2px 20px 0">${clSummary}<div class="fx" style="flex:1;min-height:0;align-items:stretch;gap:0">${clRail(st === 'priv' ? 'priv' : st === 'src' ? 'src' : 'all')}
    <div class="gr fxc" style="overflow:hidden;position:relative">${clList(st)}${st === 'all' ? thumb(46, 190) : ''}</div>
    ${st === 'src' ? pane2(0, `<div class="t3" style="padding-top:60px;text-align:center">Pick a cleaner to see what it is, what cleaning it costs, where it is and whether its application is open.</div>`) : pane2(0, st === 'priv' ? `<div class="fx" style="align-items:flex-start"><span class="gr s15 sb t0">Firefox · Browsing history</span><span class="s15 sb tn nw">18,422 values</span></div><div class="fx" style="gap:6px;margin:6px 0 2px">${tagc('Privacy', 'link')}${tagc('Cannot be undone', 'fail')}</div>${lab('What it is')}<div class="t1">The list of pages this profile visited, which the address bar suggests from.</div>${lab('If it goes')}<div class="t1">The address bar stops suggesting pages you visited. Bookmarks and sign-ins stay.</div>${lab('Facts')}<div class="pg"><span>Where</span><span class="mono">places.sqlite, table moz_historyvisits</span><span>Backup</span><span>Sprawl copies the database first and keeps the last 5 copies for 30 days</span><span>In use</span><span class="tg">Firefox is closed</span></div>` : clDet)}</div>
    ${actBar('pick', st === 'all' ? { n: 5, size: '1.4 GiB', sub: 'deleted for good · comes back by itself', noun: 'parts', safe: 'Tick the safe ones · 27.2 GiB', extra: btn('Preview', {}) } : { n: st === 'priv' ? 1 : 0, size: '2,870 values', sub: 'privacy items are deleted without the Recycle Bin', noun: 'part', safe: 'Tick the safe ones · 27.2 GiB', extra: btn('Preview', {}) })}</div><div style="height:10px;flex:none"></div>`;
  Mock.screen('cl-new', { alt: 'Mockup of the proposed Cleaners tab', states: [['all', 'Applications'], ['priv', 'Privacy'], ['src', 'Community cleaners']], render(st) {
    const P = {
      all: [[180, 265, 'ok', 'The same summary as the Advisor, split by kind of application. Toolkit: <code>controls::stackbar</code>.'],
        [135, 430, 'ok', 'The kinds of application are a rail with counts and sizes, so one kind can be shown alone. Privacy and the sources of cleaners have their own entries in place of cards at the end of the list.'],
        [560, 400, 'ok', 'Applications and parts are one outline with real columns: a part is a row under its application, not another card. Toolkit: <code>outline</code>, <code>table</code> with its tick column.'],
        [1140, 330, 'ok', 'The same pane as the Advisor, with the same two tabs. One layout to learn for both tabs.'],
        [640, 796, 'ok', 'The same bar and the same review sheet as the Advisor. Preview stays, as a button beside the goal.']],
      priv: [[135, 580, 'ok', 'Privacy is its own entry, shown only when the setting is on.'], [600, 358, 'own', 'The warning leads, and nothing is ticked for you. Today\'s rules and texts, kept.'], [1028, 652, 'ok', 'The pane says where the copy goes before a browser database is edited.']],
      src: [[135, 690, 'ok', 'Where cleaners come from: built in, community, proposed by the AI, and applications Sprawl doesn\'t know.'], [600, 420, 'ok', 'The community switch is here, where it is used, and in Settings. Toolkit: <code>settings::Form</code> rows, usable inside any page.']],
    };
    return { html: chrome('Cleaners') + clBody(st), pins: P[st] };
  } });

  // ════════════ SETTINGS ════════════
  const SECS = [
    ['general', 'General', 'gear', [
      ['Startup and navigation', 0, [['dd', 'Open Sprawl on', 'The tab used last', 'Takes effect next launch'], ['dd', 'After a scan', 'Stay where I am']]],
      ['Sizes and panels', 1, [['dd', 'Sizes in', 'Best fit'], ['tog', 'Use decimal sizes (GB)', 0], ['tog', 'Show header', 1], ['tog', 'Show file types', 1], ['tog', 'Show treemap', 1]]]]],
    ['theme', 'Theme', 'brush', []],
    ['scanning', 'Scanning', 'drive', [
      ['Folders', 0, [['txt', 'Folders to skip', p`D:\Games; C:\Work\Private`, 'Full paths separated by semicolons'], ['list', 'Program folders', [p`D:\Apps`, p`E:\Portable`], 'Add folder…', 'Folders where installed programs live, beyond Program Files. Program Files is always checked.']]],
      ['Drive selection and Explorer', 0, [['tog', 'Add "Scan with Sprawl" to Explorer', 1], ['tog', 'Scan as soon as a drive is picked', 1]]],
      ['Administrator permissions', 1, [['tog', 'Always run as administrator', 0], ['warn', 'While Sprawl runs as administrator, also allow the five below. Each lets something else act with administrator rights.'],
        ['tog', 'The Windows menu', 0, '', 1], ['tog', 'Handing an application to your uninstaller', 0, '', 1], ['tog', 'Claude Code and Codex', 0, '', 1], ['tog', 'Clean-up commands from your own folders', 0, '', 1], ['tog', 'MCP tools reading the disk', 0, '', 1]]]]],
    ['search', 'Search', 'search', [
      ['Where Search looks', 0, [['tog', 'Also read drive D: (Data)', 1], ['tog', 'Also read drive E: (Archive)', 0], ['num', 'Saved scans Search may use', '5', 'scans']]],
      ['Saved and recent searches', 0, [['tog', 'Keep recent searches', 1], ['act', 'Recent searches', ['Clear recent searches now'], '12 kept']]],
      ['Results', 1, [['tog', 'Show the Size column', 1], ['tog', 'Show the Allocated column', 0], ['tog', 'Show the Modified column', 1], ['tog', 'Show the Folder column', 1], ['num', 'Most results shown from other drives', '500', 'rows']]]]],
    ['treemap', 'Treemap', 'palette', [
      ['Colours and tiles', 0, [['dd', 'Colours', 'Classic'], ['tog', 'Folder and file names', 1], ['tog', 'Free space', 0], ['tog', 'Size by allocated space', 0]]],
      ['Tile details', 0, [['tog', 'Shading', 1], ['sld', 'Tile height on hover', 48, '120'], ['sld', 'Shading strength', 50, '100'], ['sld', 'Tilt amount', 62, '62']]],
      ['Motion and 3D', 1, [['dd', 'Map animations', 'Follow Windows'], ['tog', 'Watch for changes after a scan', 1], ['tog', '3D and tilt', 1], ['tog', 'Mirror floor', 1], ['dd', 'Smooth 3D edges', 'Medium (4x)']]]]],
    ['cleaning', 'Cleaning', 'trash', [
      ['Cleanup choices', 0, [['tog', 'Send my own files to the Recycle Bin instead of deleting them', 1], ['tog', 'Open Cleaners with my usual ticks', 1], ['num', 'Old scan warning after', '60', 'minutes']]],
      ['Keep list', 0, [['list', 'Keep during cleanup', [p`D:\Photos`, p`C:\Users\Ada\Documents\Tax`], 'A folder or file to keep, like D:\\Photos', 'Add and Remove take effect at once, without Save.', 1]]],
      ['Privacy and backups', 0, [['tog', 'Show privacy cleaners', 0, 'Cookies, history and Explorer\'s recent lists. Never ticked for you.'], ['list', 'Registry backups', ['Explorer recent lists · 2 Dec 2026 · 41 values'], '', '', 2]]],
      ['Advisor rules', 1, [['txt', 'Uninstaller', 'Path to an .exe (optional)', '', 'Browse…'], ['num', 'Smallest finding listed', '100', 'MiB'], ['num', 'Smallest cleaner part listed', '512', 'KiB'], ['num', '"Not now" hides a finding for', '30', 'days']]],
      ['Idle applications and projects', 1, [['num', 'A project counts as idle after', '90', 'days'], ['num', 'An application counts as unused after', '180', 'days'], ['num', 'A leftover needs no change for', '30', 'days'], ['num', 'A leftover\'s smallest size', '50', 'MiB']]],
      ['Duplicates', 1, [['num', 'Smallest file', '1', 'MiB'], ['num', 'How much to read', '50', 'GiB']]]]],
    ['history', 'History and alerts', 'clock', [
      ['Scan history', 0, [['tog', 'Keep scan history', 1], ['dd', 'Space for history', '1 GiB'], ['num', 'Full snapshots kept per folder', '12', ''], ['act', 'History on disk', ['Clear…'], '38 snapshots, 412 MiB']]],
      ['Low space', 1, [['tog', 'Tell me when a drive is nearly full', 1], ['dd', 'Nearly full means less free than', '10 GiB']]],
      ['Folder growth', 1, [['note', 'The daily check is scheduled: next run today at 18:00.'], ['tog', 'Tell me when a folder grows fast', 1], ['dd', 'Fast means it grew by more than', '5 GiB'], ['tog', 'Also read my user folder once a day for it', 0]]]]],
    ['ai', 'AI and connections', 'bolt', [
      ['Provider and permissions', 0, [['act', 'Detected: Claude Code is signed in on this PC', ['Use detected'], ''], ['dd', 'Provider', 'Claude Code (your login)'], ['txt', 'Server address', 'https://api.openai.com/v1', '', 'Presets ▾'], ['txt', 'Saved provider name', 'Optional', '', 'Remove'], ['txt', 'API key', '••••••••••••••••', '', 'Forget key'], ['txt', 'Model', 'Model name', '', 'Load models'], ['dd', 'Effort', 'Default'],
        ['tog', 'Let the AI search the web (asks each time)', 0], ['note', 'AI is optional. The provider receives file and folder paths and may read small text files. It cannot approve a cleanup.']]],
      ['Logs and integrations', 1, [['act', 'AI request log', ['Open', 'Clear'], '214 KiB'], ['act', 'What the AI said about folders', ['Forget what the AI said'], '31 folder labels'], ['act', 'Use Sprawl from your own Claude Code', ['Copy'], '<span class="mono">claude mcp add sprawl -- sprawl.exe --mcp</span>']]],
      ['Offline and downloads', 1, [['tog', 'Work offline', 0], ['tog', 'Check for updates automatically', 1], ['tog', 'Fetch community cleaners', 0], ['num', 'Fetch community definitions every', '7', 'days']]]]],
    ['data', 'Data and recovery', 'data', [
      ['Your data', 0, [['act', 'Settings, rules and what the Advisor remembers', ['Open Roaming data'], p`%APPDATA%\Sprawl`], ['act', 'Scan history, logs and caches', ['Open Local data'], p`%LOCALAPPDATA%\Sprawl`]]],
      ['Recovery', 1, [['act', 'Put every preference back to its default', ['Restore preference defaults…'], 'Keeps scan history, the keep list and what the Advisor remembers']]]]],
  ];
  const ctl = (r, W) => { const [k, l, v, x, y] = r;
    if (k === 'dd') return dd(v, W); if (k === 'tog') return tog(v);
    if (k === 'num') return fld(v, 64, { val: 1 }) + `<span class="t3 s12" style="width:50px">${x}</span>`;
    if (k === 'txt') return fld(v, y ? W - 36 : W + 60, {}) + (y ? btn(y, { k: 'sm', w: 88 }) : '');
    if (k === 'sld') return `<span style="width:${W - 44}px;height:4px;border-radius:2px;background:var(--line2);position:relative"><i style="position:absolute;left:0;top:0;bottom:0;width:${v}%;background:var(--acc);border-radius:2px"></i><i style="position:absolute;left:${v}%;top:-6px;width:16px;height:16px;margin-left:-8px;border-radius:50%;background:var(--acc);border:3px solid var(--pop)"></i></span><span class="tn t2 s12" style="width:36px;text-align:right">${x}</span>`;
    if (k === 'act') return v.map(b => btn(b, { k: 'sm' })).join('');
    return ''; };
  const srow = (r, W = 212) => { const [k, l, v, x, y] = r;
    if (k === 'note') return `<div class="srow"><div class="sh" style="margin:0;font-size:12px">${l}</div></div>`;
    if (k === 'warn') return `<div class="srow" style="background:color-mix(in srgb,var(--warn) 11%,transparent)"><span class="tw2">${ic('warn')}</span><div class="sl s12">${l}</div></div>`;
    if (k === 'list') return `<div class="srow" style="flex-direction:column;align-items:stretch;gap:5px"><div class="sl">${l}${y ? `<div class="sh">${y}</div>` : ''}</div>${v.map(i => `<div class="fx" style="height:28px;padding:0 10px;border-radius:4px;background:var(--hover)"><span class="gr mono el">${i}</span>${btn(r[5] === 2 ? 'Put back' : 'Remove', { k: 'sm sub' })}</div>`).join('')}
      ${r[5] === 2 ? `<div class="fx">${btn('Open browser backup folder', { k: 'sm' })}</div>` : r[5] === 1 ? `<div class="fx">${fld(x, 300)}${btn('Add', { k: 'sm' })}</div>` : `<div class="fx">${btn(x, { k: 'sm' })}</div>`}</div>`;
    const help = k === 'num' ? y : k === 'dd' || k === 'tog' || k === 'act' ? x : k === 'txt' ? x : '';
    return `<div class="srow ${r[4] === 1 && k === 'tog' ? 'child' : ''}"><div class="sl">${l}${help ? `<div class="sh">${help}</div>` : ''}</div>${ctl(r, W)}</div>`; };
  const scard = ([name, col, rows], W, sub) => `<div><div class="sgh">${name}${sub ? `<small>${sub}</small>` : ''}</div><div class="scard">${rows.map(r => srow(r, W)).join('')}</div></div>`;
  const sampleCard = narrow => `<div class="scard" style="padding:12px 14px"><div class="fx" style="${narrow ? 'flex-direction:column;align-items:stretch;gap:12px' : 'align-items:flex-start;gap:18px'}"><div class="${narrow ? '' : 'gr'}"><div class="fx">${ic('folder', 'fic')}<b class="t0 s14">Downloads</b><span class="t2">12.4 GB</span></div><div class="t3 s12" style="margin:5px 0 7px">Installers you ran once. This is how an explanation reads.</div>
    <div class="fx" style="gap:6px">${chip('Folders')}${chip('Files', 'on')}${chip('Caches')}</div><div class="fx" style="margin-top:9px;gap:9px">${dot('safe')}${dot('slow')}${dot('own')}${dot('never')}<span class="t2 s12">Safe, slow, yours, never</span></div></div>
    <div class="fxc" style="gap:7px;${narrow ? '' : 'width:214px'}"><div class="fx">${btn('Scan', { k: 'pri sm' })}${btn('Cancel', { k: 'sm' })}<span class="fx nw" style="gap:6px">${chk('on')}<span class="s12">Keep a copy</span></span></div><span class="pc" style="width:${narrow ? 'auto' : '214px'}"><i style="width:62%"></i><em>62.0 %</em></span>${fld('Search for a file', 214, { s: 'height:26px' + (narrow ? ';width:auto' : '') })}<div class="tr sel" style="border-radius:3px;padding:0 8px">Selected row</div></div></div></div>`;
  const sample = sampleCard(0);
  const presets = sel => `<div class="fx" style="gap:8px">${[['Sprawl', '#11131A', '#93C5C9'], ['Windows', '#202020', '#60CDFF'], ['Midnight', '#05060A', '#8B7CFF'], ['Paper', '#F4F1EA', '#B5562B'], ['Custom', '#1A2030', '#E8A33D']].map(([n, bg, ac], i) => `<div class="fxc" style="flex:1;gap:5px;align-items:center"><div style="width:100%;height:54px;border-radius:6px;background:${bg};border:${i === sel ? '2px solid var(--acc)' : '1px solid var(--line2)'};padding:8px;display:flex;flex-direction:column;gap:5px"><i style="height:5px;width:60%;border-radius:2px;background:${i === 3 ? '#3A3A3A' : '#E8E8E8'};opacity:.8"></i><i style="height:5px;width:85%;border-radius:2px;background:${i === 3 ? '#3A3A3A' : '#E8E8E8'};opacity:.35"></i><i style="height:9px;width:38%;border-radius:3px;background:${ac};margin-top:auto"></i></div><span class="s12 ${i === sel ? 't0 sb' : 't2'}">${n}</span></div>`).join('')}</div>`;
  const TH = { Colour: [['Light or dark', 'Like Windows'], ['Accent', 'Windows accent'], ['Accent strength', 'As Windows gives it'], ['Surfaces', 'Ink'], ['Backdrop', 'Solid'], ['Contrast', 'Normal'], ['Risk colours', 'Standard'], ['Folder icons', 'Classic yellow']],
    Shape: [['Corners', '4 / 8'], ['Chips', 'Pills'], ['Tabs', 'Underline'], ['Controls', 'Outlined'], ['Tick boxes', 'Square'], ['Bars', 'Solid'], ['Selection', 'Fill']],
    Feel: [['Press feedback', 'Lift and sink'], ['Motion', 'Subtle'], ['Finish', 'Soft depth']], 'Text and space': [['Small text', '13 px, lead words'], ['Text size', '100%'], ['Table density', 'Compact']] };
  const thCard = (g, W) => scard([g, 0, TH[g].map(([l, v]) => ['dd', l, v])], W);
  const themeCols = W => [`<div><div class="sgh">Preview<small>each pick shows at once on the whole window</small></div>${sample}</div><div><div class="sgh">Preset</div><div class="scard" style="padding:12px 14px">${presets(0)}<div class="fx" style="margin-top:10px;gap:6px">${btn('Copy theme', { k: 'sm' })}${btn('Paste theme', { k: 'sm' })}<span class="gr"></span>${btn('Back to Sprawl\'s own', { k: 'sm sub' })}</div></div></div>${thCard('Feel', W)}${thCard('Text and space', W)}`,
    `${thCard('Colour', W)}${thCard('Shape', W)}`];
  const railSet = (on, o = {}) => SECS.map(([id, n, i, groups]) => `<div class="ri ${id === on && !o.group ? 'on' : ''}" ${id === on && o.group ? 'style="color:var(--t0);font-weight:600"' : ''}>${ic(i)}<span class="gr">${n}</span>${o.subs && id !== on ? ic('chevR', 'tf inl') : ''}</div>` +
    (o.subs && id === on ? (id === 'theme' ? ['Preset', 'Colour', 'Shape', 'Feel', 'Text and space'] : groups.map(g => g[0])).map(g => `<div class="ri sub ${g === o.group ? 'on' : ''}">${g}</div>`).join('') : '')).join('');
  const setCols = (id, W) => { if (id === 'theme') return themeCols(W); const s = SECS.find(x => x[0] === id); return [0, 1].map(c => s[3].filter(g => g[1] === c).map(g => scard(g, W)).join('')); };
  Mock.R = { advBody, clBody, treeBody, chrome, SECS, scard, srow, setCols, sample, presets, railSet, clList, clDet, pane2, actBar, clSummary, steps, thCard, TH, tagc, lab, thumb };

  // Settings today: the overlay card with the "Section" dropdown
  const setOver = (inner) => chrome('Tree View') + treeBody() + `<div class="scrim"></div><div class="dlg set-over" style="left:210px;top:88px;width:940px;height:680px">${inner}</div>`;
  const setFoot = `<div class="fx" style="padding:0 28px 22px 28px;gap:16px"><span class="t1 s14" style="padding:0 12px">Cancel</span><span class="gr"></span><span class="t2 s12">Changes apply when you press Save.</span>${btn('Save', { k: 'pri lg', w: 110 })}</div>`;
  const oldPage = (id, title, icon, body) => `<div class="fx gr" style="align-items:stretch;gap:18px;padding:22px 28px 0;min-height:0"><div style="width:200px;flex:none"><div class="t2 s12" style="margin:2px 0 12px">Settings</div>${fld('Find a setting (Ctrl+F)', 200, { s: 'height:32px;margin-bottom:8px', end: ic('search') })}<div class="rail">${railSet(id)}</div></div>
    <div class="gr" style="min-width:0;padding-top:26px"><div class="fx" style="gap:12px;margin-bottom:14px"><span style="width:40px;height:40px;border-radius:8px;background:var(--rowopen);display:flex;align-items:center;justify-content:center">${ic(icon)}</span><span class="s20 sb t0">${title}</span></div>${body}</div></div>${setFoot}`;
  const orow = (l, c, help) => `<div class="fx" style="min-height:44px;align-items:${help ? 'flex-start' : 'center'}"><span style="width:205px;flex:none;padding-top:${help ? 6 : 0}px">${l}</span><span class="gr fxc" style="gap:5px">${c}${help ? `<span class="t3 s12">${help}</span>` : ''}</span></div>`;
  Mock.screen('set-now', { alt: 'Mockup of the Settings card as it is in Sprawl 1.0.16', states: [['scanning', 'Scanning, Section open'], ['cleaning', 'Cleaning'], ['theme', 'Theme']], render(st) {
    if (st === 'cleaning') return { html: setOver(oldPage('cleaning', 'Cleaning', 'trash', orow('Section', dd('Cleanup choices', 446)) + orow('Send my own files to the Recycle<br>Bin instead of deleting them', tog(1)) + orow('Open Cleaners with my usual ticks', tog(1)) + orow('Old scan warning after', `<span class="fx">${fld('60', 96, { val: 1 })}<span class="t2 s12">minutes</span></span>`) + `<div style="margin-top:6px">${btn('Reset this section', {})}</div>`)),
      pins: [[640, 214, 'lost', 'Three of Cleaning\'s 16 settings are on screen. The other 13 are in five more groups behind this dropdown, and nothing shows how many groups there are.'], [760, 560, 'lost', 'Most of the card is empty while the settings are split over six views to avoid a scrollbar.'], [606, 389, 'lost', '"Reset this section" resets only the group picked in the dropdown. Nothing on the card says that "section" means that group and not Cleaning as a whole.']] };
    if (st === 'theme') return { html: setOver(oldPage('theme', 'Theme', 'brush', `<div style="width:664px">${sample}</div><div class="t2 s12" style="margin:8px 0">Each pick shows at once on the whole window. Save keeps it; Cancel goes back.</div>` + orow('<b>Preset</b>', dd('Sprawl', 554)).replace('width:205px', 'width:110px') + `<div class="fx" style="margin:0 0 6px">${btn('Copy theme', {})}${btn('Paste theme', {})}${btn('Back to Sprawl\'s own', {})}</div>` + orow('<b>Customise</b>', dd('Colour', 554)).replace('width:205px', 'width:110px') +
        `<div style="display:grid;grid-template-columns:110px 214px 110px 214px;gap:8px 8px;align-items:center">${TH.Colour.map(([l, v]) => `<span class="t2 s12">${l}</span>${dd(v, 214)}`).join('')}</div>`)),
      pins: [[900, 431, 'lost', 'Two dropdowns stacked: Preset picks a theme, Customise picks which part of the options to show. They look the same and sit one above the other.'], [900, 503, 'lost', 'Colour, Shape, Feel, Text and space and Custom accent are five views of one page. Comparing Corners with Chips means switching back and forth.']] };
    return { html: setOver(oldPage('scanning', 'Scanning', 'drive', orow('Section', dd('Folders', 446, 'border-color:var(--acc)')) + orow('<b>Folders to skip</b>', fld(p`D:\Games; C:\Work\Private`, 446), 'Full paths separated by semicolons.') + `<div class="sb" style="margin-top:8px">Program folders</div><div class="t2 s12" style="margin:3px 0 6px;line-height:1.45">Folders where installed programs live, beyond Program Files. The Advisor checks the large folders directly inside each entry for Windows compression. Nothing is deleted.<br>Nothing added yet. Program Files is always checked.</div>${btn('Add folder...', {})}<div style="margin-top:20px">${btn('Reset this section', {})}</div>`)) +
      menu(669, 188, [{ t: 'Folders', on: 1 }, { t: 'Drive selection and Explorer' }, { t: 'Administrator permissions' }], 450, 'font-size:14px'),
      pins: [[524, 214, 'lost', 'The row is labelled "Section", but the sections are the list at the left. This dropdown switches a second level that has no name.'], [1100, 248, 'lost', 'A dropdown is used for navigation. It looks like the setting rows under it, and it hides where you are: the page title still says only "Scanning".'], [344, 250, 'lost', 'The rail gives no hint that Scanning has three parts, or which one is open.'], [330, 138, 'lost', 'Find a setting has to jump into a group that the page doesn\'t show.']] };
  } });

  // Settings proposed A: a full-window page, every group of a section visible as a card
  Mock.screen('set-new', { alt: 'Mockup of the proposed Settings page', states: SECS.map(s => [s[0], s[1]]), render(st) {
    const s = SECS.find(x => x[0] === st), cols = setCols(st, 212), ng = st === 'theme' ? 6 : s[3].length, ns = st === 'theme' ? 21 : s[3].reduce((n, g) => n + g[2].filter(r => r[0] !== 'note' && r[0] !== 'warn').length, 0);
    const html = titleBar('Settings - Sprawl') + `<div class="fx gr" style="align-items:stretch;gap:0;min-height:0">
      <div class="fxc" style="width:262px;flex:none;padding:8px 14px 16px;border-right:1px solid var(--line1);gap:10px"><div class="fx" style="height:34px"><span class="btn sub" style="padding:0 8px">${ic('back')}Back to Sprawl</span></div>${fld('Find a setting (Ctrl+F)', 234, { s: 'height:32px', i: 'search' })}<div class="rail">${railSet(st, { subs: 1 })}</div><span class="gr"></span><div class="t3 s12" style="line-height:1.45">Sprawl 1.0.16<br>Settings file: <span class="lnk">open its folder</span></div></div>
      <div class="gr fxc" style="min-width:0"><div class="fx" style="padding:16px 28px 14px;gap:12px"><span style="width:38px;height:38px;border-radius:8px;background:var(--rowopen);display:flex;align-items:center;justify-content:center">${ic(s[2])}</span><span><span class="s20 sb t0">${s[1]}</span><br><span class="t3 s12">${ng} groups · ${ns} settings, all on this page</span></span><span class="gr"></span>${st === 'theme' || st === 'ai' ? '' : btn('Reset this section…', {})}</div>
        <div class="gr tight" style="display:grid;grid-template-columns:1fr 1fr;gap:22px;padding:0 28px;align-content:start;min-height:0"><div class="scol">${cols[0]}</div><div class="scol">${cols[1]}</div></div>
        <div class="fx" style="height:60px;flex:none;padding:0 28px;border-top:1px solid var(--line1);gap:14px">${btn('Cancel', { w: 96 })}<span class="gr"></span><span class="t2 s12">Changes apply when you press Save. Lists that act at once say so.</span>${btn('Save', { k: 'pri lg', w: 120 })}</div></div></div>`;
    const pins = [[250, 60, 'ok', 'Settings is a page of the window, not a card over it, so a section has room for all its groups. Toolkit: the title row from <code>chrome</code>, a <code>rail</code>.'],
      [236, 184 + SECS.findIndex(x => x[0] === st) * 34, 'ok', 'The open section lists its groups under it. This is where the "Section" dropdown went: the second level is visible, named, and one click away.'],
      [660, 118, 'ok', 'Each group is a headed card and all of them are on screen. Toolkit: <code>settings::Form</code> rows drawn inline in cards; two columns needs a small addition (job 9).'],
      ...(st === 'theme' || st === 'ai' ? [] : [[1178, 78, 'own', 'Reset covers the whole section, and everything it resets is in view. Today it covers only the group that is on screen.']]),
      [832, 830, 'own', 'Save and Cancel stay, as today. The toolkit\'s form applies each change at once; Sprawl holds the values until Save.']];
    if (st === 'theme') pins.push([450, 330, 'ok', 'Presets are pictures of the themes. Toolkit: <code>settings::ThemeCard</code>.'], [1000, 300, 'ok', 'All 21 options at once: Corners can be compared with Chips without switching views.']);
    if (st === 'scanning') pins.push([1000, 250, 'own', 'The five permissions sit under the switch they depend on, indented, with the warning between.']);
    if (st === 'cleaning') pins.push([450, 346, 'own', 'Lists that act at once say so in place.']);
    return { html, pins };
  } });

  // Settings proposed B: today's card, with the groups in the rail (fits any window, no scrolling)
  Mock.screen('set-card', { alt: 'Mockup of the Settings card with groups in the rail', states: [['scanning', 'Scanning › Folders'], ['cleaning', 'Cleaning › Keep list'], ['theme', 'Theme › Shape']], render(st) {
    const grp = { scanning: 'Folders', cleaning: 'Keep list', theme: 'Shape' }[st], s = SECS.find(x => x[0] === st);
    const body = st === 'theme' ? `<div style="display:grid;grid-template-columns:1fr 1fr;gap:18px"><div class="scol">${thCard('Shape', 150)}</div><div class="scol"><div><div class="sgh">Preview</div>${sampleCard(1)}</div></div></div>` : `<div style="max-width:620px">${scard(s[3].find(g => g[0] === grp), 240)}</div>`;
    const html = chrome('Tree View') + treeBody() + `<div class="scrim"></div><div class="dlg set-over" style="left:210px;top:88px;width:940px;height:680px">
      <div class="fx gr" style="align-items:stretch;gap:20px;padding:22px 28px 0;min-height:0"><div style="width:230px;flex:none"><div class="t2 s12" style="margin:2px 0 12px">Settings</div>${fld('Find a setting (Ctrl+F)', 230, { s: 'height:32px;margin-bottom:8px', end: ic('search') })}<div class="rail">${railSet(st, { subs: 1, group: grp })}</div></div>
      <div class="gr" style="min-width:0;padding-top:26px"><div class="fx" style="gap:8px;margin-bottom:16px"><span class="s17 t3">${s[1]}</span>${ic('chevR', 't3')}<span class="s20 sb t0">${grp}</span><span class="gr"></span>${st === 'cleaning' ? '' : btn(`Reset ${grp}…`, { k: 'sm' })}</div>${body}</div></div>${setFoot}</div>`;
    return { html, pins: [[st === 'cleaning' ? 388 : 330, st === 'cleaning' ? 399 : 290, 'ok', 'The groups are rows under their section. Same content as today, one view per group, but the structure is in sight and the dropdown is gone.'],
      [700, 150, 'ok', 'The title says section and group.'], ...(st === 'cleaning' ? [] : [[988, 151, 'own', 'Reset names what it resets: the group on screen, as today. A list that acts at once, like the Keep list, has no Reset.']]),
      [700, 640, 'ok', 'Nothing scrolls at any window size, which keeps your no-scrollbar rule. Toolkit: this is what <code>settings::pages</code> already does (a list, one page at a time, a test fails if a page doesn\'t fit); it needs nested list entries (job 9).']] };
  } });
})();
