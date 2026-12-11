/* Screens: the four port tiers (t1 near 1:1, t2 map in a child window, t3 2D map with toolkit controls, t4 as is). */
'use strict';
(() => {
  const { ic, btn, dd, fld, chk, badge, seg, menu, titleBar, menuBar, header, tabRow, treePane, typesPane, legend, mapBar, mapBox, foot, TIP, TY } = Mock;
  const R = Mock.R, p = String.raw;
  const COUNT = '1,481,013 items &nbsp;|&nbsp; 801.5 GiB';
  const top = (o = {}) => titleBar('[C:\\] - Sprawl') + menuBar(o.menu) + header(o) + tabRow(o.tab || 'Tree View', o);
  const body = (o = {}) => `<div class="panes">${o.left || treePane(o)}${typesPane()}</div>${mapBar(o.view || 0, o)}${mapBox(o.map || 'tilt', o.mh || 254, legend() + (o.over || ''))}${foot(o.fl || TIP, o.fr || COUNT)}`;

  // ───── File View and Search content ─────
  const FILES = [
    ['ext4.vhdx', 'vhdx', '18.9 GiB', '18.9 GiB', '2026-12-08 22:41', p`C:\ProgramData\Docker\wsl\data`],
    ['pagefile.sys', 'sys', '16.0 GiB', '16.0 GiB', '2026-12-09 08:02', 'C:\\'],
    ['hiberfil.sys', 'sys', '12.7 GiB', '12.7 GiB', '2026-12-09 08:02', 'C:\\'],
    ['basegame_4_gamedata.pak', 'pak', '11.8 GiB', '11.8 GiB', '2025-10-02 19:14', p`C:\Games\Cyberpunk 2077\archive\pc\content`],
    ['basegame_3_nightcity.pak', 'pak', '9.6 GiB', '9.6 GiB', '2025-10-02 19:12', p`C:\Games\Cyberpunk 2077\archive\pc\content`],
    ['dev-box.vhdx', 'vhdx', '8.4 GiB', '8.4 GiB', '2026-11-30 17:55', p`C:\Users\Ada\AppData\Local\Packages\Ubuntu\LocalState`],
    ['win11-24h2-x64.iso', 'iso', '6.4 GiB', '6.4 GiB', '2026-03-11 10:20', p`C:\Users\Ada\Downloads`],
    ['holiday-2026-4k.mp4', 'mp4', '6.2 GiB', '6.2 GiB', '2026-08-19 21:07', p`C:\Users\Ada\Videos\2026`],
    ['ep1_shared.pak', 'pak', '5.9 GiB', '5.9 GiB', '2025-10-02 19:16', p`C:\Games\Cyberpunk 2077\archive\pc\ep1`],
    ['wedding-master.mp4', 'mp4', '5.1 GiB', '5.1 GiB', '2026-06-02 14:33', p`C:\Users\Ada\Videos\2026`],
    ['ubuntu-26.04-desktop-amd64.iso', 'iso', '4.7 GiB', '4.7 GiB', '2026-05-04 09:48', p`C:\Users\Ada\Downloads`],
    ['catalogue-2026.psd', 'psd', '3.8 GiB', '3.8 GiB', '2026-11-21 16:02', p`C:\Users\Ada\Documents\Work\Print`],
    ['MEMORY.DMP', 'sys', '2.6 GiB', '2.6 GiB', '2026-10-14 03:27', p`C:\Windows`],
  ];
  const filesPane = sel => `<div class="pane"><div class="th"><span class="n">File Name</span><span class="r" style="width:92px">Size ${ic('chevD', 'inl')}</span><span class="r" style="width:92px">Allocated</span><span style="width:130px">Modified</span><span style="width:290px">Folder</span></div>
    ${FILES.map(([n, e, s, a, m, f], i) => `<div class="tr ${i === sel ? 'sel' : ''}"><span class="n">${ic('file', 'fic f')}<span class="el">${n}</span></span><span class="r tn" style="width:92px">${s}</span><span class="r tn" style="width:92px">${a}</span><span class="tn t2" style="width:130px">${m}</span><span class="t2" style="width:290px">${f}</span></div>`).join('')}</div>`;
  const DL = p`C:\Users\Ada\Downloads`;
  const FOUND = [
    ['win11-24h2-x64.iso', '6.4 GiB', '2026-03-11 10:20', DL, 1], ['ubuntu-26.04-desktop-amd64.iso', '4.7 GiB', '2026-05-04 09:48', DL],
    ['VisualStudioOffline.zip', '3.1 GiB', '2025-12-18 11:31', DL + p`\Installers`], ['holiday-raw-footage.zip', '2.6 GiB', '2026-08-20 08:15', DL],
    ['SOLIDWORKS-2026-SP1.exe', '2.2 GiB', '2026-02-07 13:02', DL + p`\Installers`, 1], ['conference-talk-4k.mp4', '1.9 GiB', '2026-09-28 22:40', DL],
    ['Fusion360-offline-installer.exe', '1.7 GiB', '2025-06-13 17:26', DL + p`\Installers`], ['photos-2025-export.zip', '1.5 GiB', '2026-01-03 19:09', DL],
    ['drone-clip-0412.mp4', '1.4 GiB', '2026-04-12 16:51', DL], ['textures-pack-v3.zip', '1.3 GiB', '2025-11-09 12:44', DL, 1],
    ['screen-recording-11-02.mp4', '1.3 GiB', '2026-11-02 09:30', DL], ['dataset-part-1.zip', '1.2 GiB', '2026-07-22 15:18', p`D:\Downloads`],
    ['phone-backup-2025.zip', '1.2 GiB', '2025-12-30 21:12', p`D:\Downloads`], ['old-laptop-image.iso', '1.1 GiB', '2024-10-05 18:03', p`D:\Downloads`],
  ];
  const cdd = (t, on) => `<span class="chip ${on ? 'wash' : ''}">${t}${ic('chevD', 'inl')}</span>`;
  const searchBody = `<div class="pane" style="flex:1;margin:2px 20px 0">
    <div class="fx" style="padding:12px 16px 8px;gap:8px">${fld(p`\downloads\ &gt;1gb` + '<span style="display:inline-block;width:1px;height:16px;background:var(--t0);vertical-align:-3px;margin-left:1px"></span>', 520, { val: 1, focus: 1, i: 'search', s: 'height:34px;font-size:14px', end: ic('x', 't3') })}${btn(ic('q'), { s: 'width:34px;height:34px;padding:0' })}${btn(ic('clock'), { s: 'width:34px;height:34px;padding:0' })}
      <span class="sb t0 s14" style="margin-left:8px">14 found</span><span class="t2">· 31.6 GiB</span><span class="gr"></span>${btn('Use as filter', {})}${btn('Map', { i: 'grid' })}${btn('Delete…', { i: 'trash' })}</div>
    <div class="fx" style="padding:0 16px 8px;gap:6px">${cdd('Kind')}${cdd('Type')}${cdd('Size: over 1 GiB', 1)}${cdd('Modified')}${cdd(p`Where: \downloads\ `, 1)}${cdd('More')}<span class="gr"></span><span class="t3 s12">Search in</span>${dd('C: and D:', 128, 'height:26px;font-size:12.5px')}</div>
    <div class="t3 s12" style="padding:0 16px 9px">Type part of a name. <span class="mono">\\folder\\</span> keeps to a folder, <span class="mono">&gt;1gb</span> to a size, <span class="mono">ext:mp4</span> to a type. Enter shows the first result in the tree; F2 renames.</div>
    <div class="th" style="border-top:1px solid var(--line1)"><span style="width:34px;display:flex;justify-content:center">${chk('mix')}</span><span class="n">Name</span><span class="r" style="width:96px">Size ${ic('chevD', 'inl')}</span><span style="width:140px">Modified</span><span style="width:440px">Folder</span></div>
    ${FOUND.map(([n, s, m, f, pick]) => `<div class="tr ${pick ? 'sel' : ''}"><span style="width:34px;display:flex;justify-content:center">${chk(pick ? 'on' : '')}</span><span class="n">${ic('file', 'fic f')}<span class="el">${n.replace(/\.(\w+)$/, '<span class="t3">.$1</span>')}</span></span><span class="r tn" style="width:96px">${s}</span><span class="tn t2" style="width:140px">${m}</span><span class="t2" style="width:440px">${f}</span></div>`).join('')}
    <span class="gr"></span><div class="t3 s12" style="padding:8px 16px;border-top:1px solid var(--line1)">Results on D: come from its saved scan of 6 December 2026. &nbsp;<span class="lnk">Scan D: now</span></div></div>`;

  // ───── menus ─────
  const OPT = on => [{ t: 'Settings...', k: 'Ctrl+Shift+S', ck: 0 }, '-', { t: 'Show', sub: 1, ck: 0 }, { t: 'Sizes in', sub: 1, ck: 0, on: on === 'Sizes in' }, { t: 'Map', sub: 1, ck: 0, on: on === 'Map' }, { t: 'Sort by', sub: 1, ck: 0 },
    { t: 'Scan as Soon as a Drive Is Picked', ck: 1 }, '-', { t: 'Restart as Administrator', ck: 0 }, { t: 'Always Run as Administrator', ck: 0 }, { t: 'Add "Scan with Sprawl" to Explorer', ck: 1 }, '-', { t: 'Setup Wizard...', ck: 0 }];
  const MAPSUB = [{ t: '3D', k: 'Ctrl+Shift+T', ck: 1 }, { t: 'Folder and File Names', k: 'Ctrl+Shift+N', ck: 1 }, { t: 'Allocated Size', ck: 0 }, { t: 'Cushion Shading', ck: 1 }, { t: 'Free Space', ck: 0 }, { t: 'Mirror Floor', ck: 1 }, { t: 'Live Change Pulses', ck: 1 }, { t: '3D Antialiasing', sub: 1, ck: 0 }];
  const ROWMENU = [{ t: 'Open', i: 'open' }, { t: 'Show in Explorer', i: 'folder' }, { t: 'Command Prompt Here', i: 'term' }, { t: 'Copy Path', i: 'copy' }, '-', { t: 'Show on Treemap', i: 'grid' }, { t: 'Expand All', i: 'list' }, { t: 'Copy Name and Size', i: 'copy' }, '-',
    { t: 'Delete (to Recycle Bin)', i: 'trash', k: 'Del' }, { t: 'Delete Permanently', i: 'trash', red: 1, k: 'Shift+Del' }, { t: 'Overwrite and delete...', i: 'shield', red: 1 }, '-', { t: 'Windows menu...', i: 'more', on: 1 }];
  const tight = (x, y, w, items) => `<div class="menu" style="left:${x}px;top:${y}px;width:${w}px">${items.map(m => m === '-' ? '<div class="sep"></div>' : m.h ? `<div class="lab" style="padding:4px 10px 1px">${m.h}</div>` : `<div class="mi ${m.on ? 'on' : ''}" style="height:24px"><span class="gr">${m.t}</span>${m.sub ? ic('chevR', 't2') : ''}</div>`).join('')}</div>`;
  const MOREVIEWS = [{ h: 'Size' }, { t: 'Rings' }, { t: 'Flame Stack' }, { t: 'Waffle', on: 1 }, { t: 'Suds' }, { t: 'Stained Glass' }, { h: 'What can go' }, { t: 'Flow' }, { h: 'Over time' }, { t: 'Tideline' }, '-', { t: 'For fun', sub: 1 }];

  // ───── overlays on the map ─────
  const hud = `<div class="glass" style="right:10px;top:10px;width:336px;padding:9px 12px 8px">
    <div class="fx"><span class="sb t0 s14 gr">Reading</span><span class="sb t0 tn s14">62 %</span></div>
    <div class="blk" style="margin:7px 0 8px">${Array.from({ length: 280 }, (_, k) => `<i ${k < 174 ? `style="background:var(--acc);opacity:${(.3 + ((k * 37) % 11) / 16).toFixed(2)}"` : ''}></i>`).join('')}</div>
    <div style="display:grid;grid-template-columns:auto 1fr auto 1fr;gap:3px 10px;font-size:12px"><span class="t3">Files</span><span class="tn t0">918,420</span><span class="t3">Data found</span><span class="tn t0">512.6 GiB</span><span class="t3">Folders</span><span class="tn t0">141,207</span><span class="t3">Items a second</span><span class="tn t0">214,300</span></div>
    <div style="margin-top:7px">${[['mp4', 82, '96.1 GiB'], ['pak', 61, '71.4 GiB'], ['dll', 44, '52.0 GiB']].map(([e, w, v]) => `<div class="lane"><span class="t2">.${e}</span><span><i style="width:${w}%;background:${TY[e][0]}"></i></span><span class="tn t2" style="text-align:right">${v}</span></div>`).join('')}</div></div>`;
  const histPanel = `<div class="glass" style="right:10px;bottom:10px;width:446px;padding:10px 14px 11px">
    <div class="fx"><span class="sb t0 s14">History</span>${badge('Now')}<span class="gr"></span><span class="t3">${ic('x')}</span></div>
    <div class="t3 s12" style="margin:3px 0 9px">12 scans of C:\\ since 14 September 2026</div>
    <div class="fx" style="gap:12px">${btn('Play', { k: 'sm', i: 'play' })}<span class="gr" style="position:relative;height:18px"><span style="position:absolute;left:0;right:0;top:8px;height:3px;border-radius:2px;background:var(--line2)"></span>${Array.from({ length: 12 }, (_, k) => `<i style="position:absolute;left:${(k / 11 * 100).toFixed(1)}%;top:5px;width:1.5px;height:9px;background:var(--t3)"></i>`).join('')}<i style="position:absolute;right:-7px;top:1px;width:16px;height:16px;border-radius:50%;background:var(--acc);border:3px solid var(--pop)"></i></span><span class="tn s12 t2 nw">9 Dec, 08:14</span></div>
    <div class="s12 t2" style="margin-top:9px">Grew most: <span class="mono">${p`C:\Users\Ada\Videos`}</span> &nbsp;<b class="ta">+18.2 GiB</b></div>
    <div class="fx s12 t2" style="gap:14px;margin-top:7px">${[['var(--alert)', 'Grew'], ['var(--good)', 'Shrank'], ['var(--link)', 'New'], ['var(--t3)', 'Unchanged']].map(([c, t]) => `<span class="fx" style="gap:6px"><i class="sw12" style="background:${c}"></i>${t}</span>`).join('')}</div></div>`;
  const mapTip = (x, y) => `<div class="tip" style="left:${x}px;top:${y}px"><b class="t0">holiday-2026-4k.mp4</b><br><span class="t2">6.2 GiB · MP4 video · changed 19 August 2026</span></div>`;

  // ════════════ TIER 1: near 1:1 ════════════
  const CHROME1 = [
    [330, 20, 'ok', 'The title row with its caption buttons, drag area and the snap layouts on the maximise button. Toolkit: <code>chrome</code>.'],
    [205, 60, 'job', 'The menu bar inside the window: Alt lights it, Alt+F, O and H open a menu, and the pointer moving along it switches menus. The toolkit has only the Mac system bar (<code>menu_bar</code>). Job 2.'],
    [250, 108, 'ok', 'Drive dropdown and Scan: <code>dropdown</code>, <code>controls::button</code> with an icon.'],
    [620, 108, 'ok', 'The header cards, their soft shadow and the drive bar: <code>controls::display</code>, the Gaussian shadow, <code>slider::draw_progress_with</code>.'],
    [108, 196, 'job', 'Tabs with a line that slides to the picked tab, and count pills. <code>segments</code> has the counts but draws a filled bar. Job 3 adds the underline look.'],
    [1300, 195, 'ok', 'The filter box: <code>controls::field::FramedField</code>.']];
  Mock.screen('t1', { alt: 'Mockup of Sprawl ported almost one to one', states: [['tree', 'Tree View'], ['files', 'File View'], ['search', 'Search'], ['menu', 'Options menu'], ['ctx', 'Row menu'], ['scan', 'Scanning'], ['hist', 'History']],
    render(st) {
      if (st === 'files') return { html: top({ tab: 'File View' }) + body({ left: filesPane(3), path: p`C:\Games\Cyberpunk 2077\archive\pc\content &nbsp;(21.4 GiB)` }), pins: [
        [300, 233, 'ok', 'File View is the same <code>table</code> without the outline: sorting, column widths that are remembered, and a list that stays quick at 1.2 million rows.'],
        [250, 334, 'ok', 'The picked rows are a <code>select::Selection</code>, so Shift and Ctrl picking work as in the tree.'],
        [1060, 234, 'job', 'A right-click on the heading shows and hides columns. The toolkit\'s table can\'t hide a column yet (roadmap L4). Job 5.'],
        [680, 700, 'job', 'The map follows the picked file, as today. Job 1.']] };
      if (st === 'search') return { html: top({ tab: 'Search' }) + searchBody + foot('3 picked · 9.9 GiB &nbsp;&nbsp; Del deletes, F2 renames, Ctrl+Enter shows in the tree', '14 results'), pins: [
        [300, 247, 'ok', 'The search box is drawn in the first frame and has the keyboard focus, which you put first. Toolkit: <code>FramedField</code> over <code>textfield::FieldInput</code>, with its clear button.'],
        [668, 287, 'ok', 'Filter chips that open a menu: <code>controls::chip</code> with <code>popup</code>.'],
        [130, 348, 'ok', 'The tick column and the tick in the heading are part of <code>table</code>.'],
        [300, 392, 'ok', 'Rename in place (F2): <code>rename</code>.'],
        [1324, 233, 'own', 'Delete, its checks and its Undo stay Sprawl\'s own code (<code>search_delete.rs</code>). Only the buttons and the dialog are redrawn.'],
        [640, 345, 'own', 'The query language and the search over saved scans are untouched: they are not UI.']] };
      if (st === 'menu') return { html: top({ menu: 'Options' }) + body() + menu(60, 80, OPT('Map'), 320) + menu(378, 185, MAPSUB, 300), pins: [
        [205, 60, 'job', 'The bar itself is job 2. Everything that opens from it is on main today.'],
        [220, 222, 'ok', 'Menus with ticks, shortcuts and cascades: <code>menu</code> and <code>submenu</code>. The shortcuts are registered once in <code>commands</code> and shown here from the same table.'],
        [620, 303, 'ok', 'A cascade opens after the toolkit\'s submenu delay and keeps its parent row lit.'],
        [530, 452, 'ok', 'Menus keep their shadow, which WinUI\'s MenuFlyout clips. That was the reason Sprawl rebuilt its menus by hand (<code>menu.rs</code>, <code>menubar.rs</code>: 2,650 lines that go away).']] };
      if (st === 'ctx') return { html: top() + body({ sel: 1 }) + menu(150, 290, ROWMENU, 262), pins: [
        [340, 312, 'ok', 'The row menu with icons, a shortcut column and red icons on the two actions that can\'t be undone: <code>menu</code>.'],
        [360, 618, 'own', 'The three ways to delete, and their dialogs, stay Sprawl\'s own.'],
        [340, 659, 'own', 'Explorer\'s own right-click menu stays in <code>shellmenu.rs</code>. It needs only the window\'s handle, which <code>cx.window()</code> gives. The toolkit\'s own shell menu is put off by its owner.'],
        [800, 700, 'ok', 'The same menu opens from a tile of the map.']] };
      if (st === 'scan') return { html: top({ scanning: 1, status: 'Reading the file table… 62 %', prog: 62, busy: 'Scanning C: · 62 %' }) + body({ over: hud, fl: 'Reading the file table of C: · 918,420 files so far', fr: '1,059,627 items &nbsp;|&nbsp; 512.6 GiB' }), pins: [
        [250, 150, 'ok', 'Stop replaces Scan, and the thin bar fills: <code>controls::button</code>, <code>slider</code>.'],
        [928, 195, 'ok', 'The pill for work in the background, with a spinner and a count. It opens a list of the jobs: <code>popover</code>.'],
        [1160, 600, 'ok', 'The scan panel over the map is a translucent card that the painter draws on top of the frame.'],
        [600, 700, 'job', 'While scanning, the map changes many times a second as folders arrive. This is the hardest case for job 1: every frame is copied back from the GPU and shown.'],
        [330, 380, 'ok', 'Rows arrive in the tree as they are read. Only the changed rows are repainted (<code>App::damage_regions</code>).']] };
      if (st === 'hist') return { html: top() + body({ hist: 1, over: histPanel }), pins: [
        [1240, 557, 'ok', 'History is a toggle button in the map bar.'],
        [1180, 696, 'ok', 'The History panel: <code>timeline</code> for the strip of scans, <code>slider</code>, <code>controls::button</code>.'],
        [600, 700, 'job', 'Playing the scans as a time-lapse animates the whole map. Job 1.']] };
      return { html: top() + body({ over: mapTip(520, 86) }), pins: CHROME1.concat([
        [330, 320, 'ok', 'The tree: <code>outline</code> keeps which rows are open and asks for children only when a row opens, <code>table</code> gives the columns, and Sprawl draws each row. The 1.2 million items stay in Sprawl\'s own model.'],
        [568, 286, 'ok', 'The percent cell is the toolkit\'s cell meter: <code>slider::draw_progress_with</code>.'],
        [56, 308, 'job', 'Sprawl\'s 45 icons are glyphs of the Segoe Fluent Icons font. The toolkit\'s text engine knows three faces (Ui, Semibold, Mono). Job 4 adds an icon face, so every icon keeps its exact shape.'],
        [1060, 234, 'job', 'Showing and hiding columns from the heading. Job 5.'],
        [598, 557, 'ok', 'The map bar: <code>controls::button</code> in a joined group, <code>menu_button</code> for More views and Colour.'],
        [680, 730, 'job', 'The 3D map is drawn by Direct3D. Here each frame is copied back from the GPU and handed to the painter as a picture. The toolkit can show a picture (<code>picture</code>, <code>Painter::image</code>), but not one that changes every frame without a rescale and a second copy. Job 1.'],
        [470, 640, 'own', '<code>gpu.rs</code>, <code>scene.rs</code>, the shaders and all 20 views are kept as they are; only where the frame ends up changes.'],
        [840, 676, 'ok', 'Because the map is now an ordinary picture, the tooltip, the legend, the scan panel and the History panel are drawn over it like anything else.'],
        [680, 845, 'ok', 'The footer is two lines of text.']]) };
    } });

  // ════════════ TIER 2: same chrome, map in a child window ════════════
  Mock.screen('t2', { alt: 'Mockup of Sprawl with the map in a child window', states: [['map', '3D map'], ['city', 'City'], ['pop', 'A menu over the map']],
    render(st) {
      if (st === 'city') return { html: top() + body({ view: 1, map: 'city', path: 'C:\\ &nbsp;(801.5 GiB)', fl: 'City skyline: footprint is size, height is item count, windows show how recently it changed. Drag to turn.' }), pins: [
        [598, 557, 'ok', 'City, Galaxy and the 17 other views run unchanged. They already draw into this swap chain.'],
        [680, 700, 'ok', 'Dragging to turn the city goes straight to the child window, as it does today.'],
        [362, 804, 'own', 'The legend and the folder names are drawn inside the child by Sprawl, not by the toolkit.']] };
      if (st === 'pop') return { html: top() + body() + tight(262, 572, 232, MOREVIEWS), pins: [
        [330, 592, 'ok', 'The menu is the toolkit\'s own.'],
        [600, 700, 'lost', 'Nothing the painter draws can be on top of a child window. While a menu or a dialog covers the map, the toolkit parks the child and shows a still of its last frame in its place (<code>capture_child</code>). The map stands still until the menu closes: no pulses, no hover.'],
        [900, 700, 'lost', 'The same holds for Settings, the review sheet and every dialog over the map. Today the map keeps moving behind the scrim.']] };
      return { html: top() + body({ over: mapTip(520, 86) }), pins: [
        [205, 60, 'job', 'The window around the map is tier 1\'s: the menu bar (job 2), underline tabs (job 3), the icon face (job 4) and the column menu (job 5).'],
        [680, 730, 'ok', 'The map is a real child window in a slot of the layout, with today\'s Direct3D 11 swap chain presenting straight into it. Toolkit: <code>child_window</code>, on main today. No frame is copied back, so job 1 is not needed and the map costs what it costs now.'],
        [362, 804, 'own', 'The painter can\'t reach into the child. The legend, the folder names, the scan panel and the History panel have to be drawn inside it by Sprawl, with Direct2D on the same surface: about a week of Sprawl\'s own work, and a second way of drawing text to keep in step with the first.'],
        [840, 676, 'own', 'The tooltip over the map can\'t be the toolkit\'s either. It is drawn inside the child too.'],
        [1345, 700, 'ok', 'While the window is moved or resized the toolkit covers the child and shows it again when the size settles.'],
        [598, 557, 'lost', 'Tweaks and the Theme page keep 13 of 21 options: the looks of job 6 are not built in this tier.']] };
    } });

  // ════════════ TIER 3: 2D map, toolkit controls, Sprawl's colours ════════════
  const mapBar3 = `<div class="mapbar">${btn('Colour: Types', { dd: 1, s: 'height:26px;font-size:12.5px' })}${btn('Tweaks', { i: 'palette', s: 'height:26px;font-size:12.5px' })}<span class="gr el t2 s12" style="text-align:center">${p`C:\Users\Ada\Videos\2026 &nbsp;(41.8 GiB)`}</span>${btn('History', { i: 'clock', s: 'height:26px;font-size:12.5px' })}</div>`;
  const top3 = (o = {}) => titleBar('[C:\\] - Sprawl', { menus: 1, open: o.menu }) + header(o) + tabRow('Tree View', o);
  const body3 = (o = {}) => `<div class="panes">${treePane(o)}${typesPane()}</div>${mapBar3}${mapBox('flat', 294, legend() + (o.over || ''))}${foot(TIP, COUNT)}`;
  const sel3 = (l, c, h) => `<div class="srow"><div class="sl">${l}${h ? `<div class="sh">${h}</div>` : ''}</div>${c}</div>`;
  const stp = v => `<span class="stp"><b>−</b><span>${v}</span><b>+</b></span>`;
  Mock.screen('t3', { alt: 'Mockup of Sprawl with a flat map and the toolkit\'s controls', states: [['tree', 'Tree View'], ['menu', 'Options menu'], ['theme', 'Theme page']],
    render(st) {
      if (st === 'menu') return { html: top3({ menu: 'Options' }) + body3() + menu(151, 38, OPT('Sizes in'), 320) + menu(469, 115, ['Best fit', 'Bytes', 'KB', 'MB', 'GB', 'TB'].map((t, i) => ({ t, ck: i === 0 ? 1 : 0 })), 170), pins: [
        [330, 60, 'ok', 'A menu button in the title row opens the same <code>menu</code> as tier 1, with the same cascades and shortcuts.'],
        [300, 20, 'lost', 'Three separate buttons are not a menu bar: with Options open, moving the pointer to Help does not switch to it. Alt+F, Alt+O and Alt+H still open them, through <code>commands</code>.'],
        [240, 163, 'lost', 'The Map menu loses 3D, Mirror Floor, Live Change Pulses and 3D Antialiasing, along with the views they belong to.'],
        [560, 200, 'ok', 'A group where one item is picked: <code>menu</code>\'s radio rows.']] };
      if (st === 'theme') {
        const html = titleBar('Settings - Sprawl') + `<div class="fx gr" style="align-items:stretch;gap:0;min-height:0">
          <div class="fxc" style="width:262px;flex:none;padding:8px 14px 16px;border-right:1px solid var(--line1);gap:10px"><div class="fx" style="height:34px"><span class="btn sub" style="padding:0 8px">${ic('back')}Back to Sprawl</span></div>${fld('Find a setting (Ctrl+F)', 234, { s: 'height:32px', i: 'search' })}<div class="rail">${R.railSet('theme')}</div><span class="gr"></span><div class="t3 s12" style="line-height:1.45">Sprawl 1.0.16<br>Settings file: <span class="lnk">open its folder</span></div></div>
          <div class="gr fxc" style="min-width:0"><div class="fx" style="padding:16px 28px 14px;gap:12px"><span style="width:38px;height:38px;border-radius:8px;background:var(--rowopen);display:flex;align-items:center;justify-content:center">${ic('brush')}</span><span><span class="s20 sb t0">Theme</span><br><span class="t3 s12">3 groups · 8 settings, all on this page</span></span></div>
            <div class="gr" style="display:grid;grid-template-columns:1fr 1fr;gap:22px;padding:0 28px;align-content:start;min-height:0">
              <div class="scol"><div><div class="sgh">Preview<small>each pick shows at once on the whole window</small></div>${R.sample}</div><div><div class="sgh">Preset</div><div class="scard" style="padding:12px 14px">${R.presets(0)}<div class="fx" style="margin-top:10px;gap:6px">${btn('Copy theme', { k: 'sm' })}${btn('Paste theme', { k: 'sm' })}<span class="gr"></span>${btn('Back to Sprawl\'s own', { k: 'sm sub' })}</div></div></div></div>
              <div class="scol"><div><div class="sgh">Look</div><div class="scard">
                ${sel3('Light or dark', seg(['Light', 'Dark', 'Like Windows'], 2))}${sel3('Accent', dd('Windows accent', 230))}${sel3('Surfaces', dd('Ink', 230), 'Ink, Tinted or Neutral')}${sel3('Backdrop', seg(['Solid', 'Mica', 'Acrylic'], 0))}
                ${sel3('Corners', stp('4 px'), 'Cards and menus take twice this')}${R.srow(['sld', 'Shadows', 60, '60 %'], 230)}${sel3('Motion', seg(['Off', 'Snappy', 'Fluent', 'Soft'], 1))}${sel3('Risk colours', seg(['Standard', 'Colour-blind safe'], 0))}</div></div>
                <div><div class="sgh">Not in this tier<small>fixed at Sprawl's own picks</small></div><div class="scard" style="padding:10px 14px;opacity:.75;font-size:12.5px;line-height:1.6"><span class="t2">Fixed:</span> pill chips · underline tabs · outlined controls · square tick boxes · solid bars · filled selection · lift-and-sink press · small text 13 px with lead words · text size 100% · compact tables.<br><span class="t2">Left out:</span> accent strength · contrast · folder icon colour.</div></div></div></div>
            <div class="fx" style="height:60px;flex:none;padding:0 28px;border-top:1px solid var(--line1);gap:14px">${btn('Cancel', { w: 96 })}<span class="gr"></span><span class="t2 s12">Changes apply when you press Save.</span>${btn('Save', { k: 'pri lg', w: 120 })}</div></div></div>`;
        return { html, pins: [
          [1000, 118, 'ok', 'Every row is a kind the toolkit\'s settings form draws today: up to four choices are a segmented bar, more are a dropdown, a number is a stepper or a slider. Toolkit: <code>settings::Form</code>.'],
          [1000, 322, 'ok', 'Corners, shadows and motion are what the toolkit\'s <code>appearance</code> carries, so these three act on every control with no new code.'],
          [1000, 247, 'own', 'Surfaces and risk colours are Sprawl\'s own token maths, which ports as it is: a palette is plain numbers here.'],
          [1100, 507, 'lost', '13 of the 21 Theme options go. Eight are looks that the toolkit\'s controls would have to learn (job 6); the window keeps your picks for those. The other five are fixed or left out only to keep this tier small, and could come back cheaply.'],
          [360, 306, 'ok', 'Presets shown as pictures: <code>settings::ThemeCard</code>.']] };
      }
      return { html: top3() + body3({ over: mapTip(520, 96) }), pins: [
        [300, 20, 'ok', 'File, Options and Help are three menu buttons in the title row, which the toolkit draws itself: <code>controls::menu_button</code> inside <code>chrome</code>. The menu bar\'s row is gone, and the map gains its 40 px.'],
        [108, 156, 'job', 'Underline tabs with counts are the one look this tier asks of the toolkit (job 3). Without it they are tier 4\'s filled bar.'],
        [56, 268, 'job', 'Icons are the toolkit\'s own drawn glyphs, not Segoe Fluent Icons. About ten that Sprawl needs are missing and would be added: a day\'s work.'],
        [330, 300, 'ok', 'Buttons, fields, dropdowns, tick boxes and tables are the toolkit\'s as they come, coloured by Sprawl\'s tokens. From a metre away it is Sprawl; close up, presses and chips are the toolkit\'s.'],
        [680, 690, 'own', 'A flat cushion treemap with nested folders, laid out and shaded by Sprawl\'s own <code>treemap.rs</code> on the CPU and handed to the painter as a picture. It changes only when the scan or the zoom does, so the toolkit\'s picture path of today is enough. The cost of shading at 4K has to be measured.'],
        [256, 517, 'lost', 'City, Galaxy and the 17 other views are gone, and with them the tilt, the mirror floor and the change pulses. <code>gpu.rs</code>, <code>scene.rs</code>, <code>galaxy.rs</code> and the views (about 5,000 lines) are dropped or parked.'],
        [362, 804, 'ok', 'Legend, names, tooltip, scan panel and History are drawn by the painter over the picture.']] };
    } });

  // ════════════ TIER 4: as is ════════════
  const NAV = [['Tree View', 'grid'], ['File View', 'list'], ['Advisor', 'spark', 14], ['Cleaners', 'brush', 11], ['Search', 'search']];
  const rail4 = on => `<div class="fxc" style="width:232px;flex:none;background:var(--rail);padding:8px;border-right:1px solid var(--line1)"><div class="rail">${NAV.map(([t, i, n]) => `<div class="ri ${t === on ? 'on' : ''}" style="height:36px;${t === on ? 'font-weight:600;color:var(--t0)' : ''}">${ic(i)}<span class="gr">${t}</span>${n ? badge(n, 'mut') : ''}</div>`).join('')}</div><span class="gr"></span><div class="rail"><div class="ri ${on === 'Settings' ? 'on' : ''}" style="height:36px;${on === 'Settings' ? 'font-weight:600;color:var(--t0)' : ''}">${ic('gear')}<span class="gr">Settings</span></div></div></div>`;
  const bar4 = `<div class="fx" style="height:52px;flex:none;padding:0 20px;gap:10px">${dd('[C:] Local Disk', 200)}${btn('Scan', { k: 'pri', i: 'search', w: 78 })}<span class="gr el t2 s12" style="padding-left:6px">801.5 GiB used of 929.1 GiB · 127.6 GiB free · 1,284,611 files · read in 4.21 s</span>${fld('Filter', 240, { i: 'filter' })}${btn(ic('more'), { s: 'width:32px;padding:0' })}</div>`;
  const frame4 = (on, main) => titleBar('Sprawl') + `<div class="fx gr" style="align-items:stretch;gap:0;min-height:0">${rail4(on)}<div class="gr fxc" style="min-width:0">${main}</div></div>`;
  const KINDS = [['All', 11], ['Browsers', 3], ['Chat', 2], ['Games', 1], ['Media', 1], ['Developer tools', 2], ['Windows', 1], ['Other', 1]];
  const srow4 = r => r[0] === 'num' ? `<div class="srow"><div class="sl">${r[1]}</div>${stp(r[2])}<span class="t3 s12" style="width:50px">${r[3]}</span></div>` : R.srow(r, 260);
  const scard4 = ([name, , rows]) => `<div><div class="sgh">${name}</div><div class="scard">${rows.map(srow4).join('')}</div></div>`;
  Mock.screen('t4', { alt: 'Mockup of Sprawl built only from what the toolkit has today', states: [['tree', 'Tree View'], ['cleaners', 'Cleaners'], ['settings', 'Settings']],
    render(st) {
      if (st === 'cleaners') return { cls: 'stock', html: frame4('Cleaners', bar4 + `<div class="pane" style="flex:1;margin:0 20px">${R.clSummary}
          <div class="fx" style="height:46px;flex:none;padding:0 12px;border-bottom:1px solid var(--line1)">${seg(KINDS.map(([t, n]) => `${t}${badge(n)}`), 0, 'font-size:12.5px')}</div>
          <div class="fx" style="flex:1;min-height:0;align-items:stretch;gap:0"><div class="gr fxc" style="overflow:hidden;position:relative">${R.clList('all')}${R.thumb(46, 170)}</div>${R.pane2(0, R.clDet)}</div>
          ${R.actBar('pick', { n: 5, size: '1.4 GiB', sub: 'deleted for good · comes back by itself', noun: 'parts', safe: 'Tick the safe ones', nogoal: 1 })}</div><div style="height:10px;flex:none"></div>`), pins: [
        [1134, 209, 'ok', 'The rail is taken by the five tabs, so the kinds of application are a <code>segments</code> bar with counts, exactly as the toolkit draws it.'],
        [520, 330, 'ok', 'Applications and their parts: <code>outline</code> and <code>table</code> with its tick column.'],
        [1140, 400, 'ok', 'The details pane: <code>propgrid</code>, <code>controls::chip</code>, <code>controls::button</code>.'],
        [770, 818, 'ok', 'The action bar: <code>stepper</code> and buttons. The review opens as an <code>overlay::Sheet</code>.'],
        [1240, 209, 'lost', 'Privacy cleaners and the sources of cleaners have no place of their own here. They become two more segments or move to Settings.'],
        [700, 119, 'lost', 'The summary\'s colours are the toolkit\'s neutral greys; only the accent is Sprawl\'s.']] };
      if (st === 'settings') return { cls: 'stock', html: frame4('Settings', `<div class="fx" style="height:58px;flex:none;padding:0 20px"><span class="s20 sb t0">Settings</span></div>
          <div class="fx" style="height:40px;flex:none;padding:0 20px">${seg(R.SECS.map(s => s[1]), 5, 'font-size:12.5px')}</div>
          <div class="gr" style="position:relative;overflow:hidden;padding:14px 20px 0"><div class="scol" style="width:820px">${R.SECS[5][3].map(scard4).join('')}</div>${R.thumb(14, 250)}</div>`), pins: [
        [116, 835, 'ok', 'Settings is a page of the rail, not a card over the window.'],
        [1084, 119, 'ok', 'The nine sections are a <code>segments</code> bar.'],
        [660, 300, 'ok', 'The page is the toolkit\'s inline form: one column of headed cards, 820 px wide, with its own rows (switch, dropdown, stepper, text, action). Toolkit: <code>settings::Form::inline</code>.'],
        [1345, 300, 'lost', 'Cleaning has 16 settings in six groups. One column can\'t hold them, so the page scrolls. That breaks your no-scrollbar rule; the other form the toolkit has (<code>settings::pages</code>) never scrolls but tops out at 780 × 420, which is today\'s problem again.'],
        [1000, 190, 'lost', 'The toolkit\'s form applies each change at once. Save and Cancel are gone, unless Sprawl holds the values itself.'],
        [1100, 500, 'lost', 'A quarter of the window is empty beside the column.']] };
      return { cls: 'stock', html: frame4('Tree View', bar4 + `<div class="panes" style="padding:0 20px 4px">${treePane()}${typesPane()}</div>
          <div class="fx" style="height:40px;flex:none;padding:0 20px">${btn(ic('up'), { s: 'width:30px;padding:0' })}<span class="sb t0" style="margin-left:4px">C:\\</span><span class="t3 s12">801.5 GiB · click a tile to go in</span><span class="gr"></span>${btn('Colour: Types', { dd: 1 })}${btn('History', { i: 'clock' })}</div>
          ${mapBox('one', 320)}${foot(TIP, COUNT)}`), pins: [
        [118, 62, 'ok', 'The five tabs are the toolkit\'s navigation rail, drawn as its other applications have it: <code>rail</code>.'],
        [520, 20, 'lost', 'Sprawl\'s tab row with the sliding line, the three header cards and the brand card are gone. The scan facts are one line.'],
        [1323, 41, 'lost', 'No menu bar. File, Options and Help are one menu button; the shortcuts still work through <code>commands</code>.'],
        [600, 230, 'ok', 'The tree and the types table: <code>outline</code> and <code>table</code>, with the toolkit\'s rows and its drawn glyphs.'],
        [247, 490, 'ok', 'Up and the path: <code>controls::icon_button</code>.'],
        [760, 680, 'lost', 'The map is the toolkit\'s <code>treemap</code>: one level of flat tiles and a Rest tile. No folders inside folders, no cushion shading, no single files. You click a folder to go in and press Up to come back. All 3D views are gone.'],
        [600, 448, 'lost', 'The toolkit\'s own neutral palette with Sprawl\'s accent. The Ink surfaces are gone, and the Theme page shrinks to six rows.']] };
    } });
})();
