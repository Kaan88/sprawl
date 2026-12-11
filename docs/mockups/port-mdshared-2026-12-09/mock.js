/* Mockup kit: icons, controls, the shared window parts, the map painters and the figure mounting.
   Screens are in screens.js and register themselves with Mock.screen(id, def). */
'use strict';
const Mock = (() => {
  // ───── icons (16 px grid, stroked) ─────
  const P = {
    folder: '<path d="M1.5 4h4.2l1.4 1.6h7.4v7.9h-13z"/>',
    file: '<path d="M4 1.5h5l3 3v10H4z"/><path d="M9 1.5v3h3"/>',
    drive: '<rect x="1.5" y="5.5" width="13" height="5" rx="1.6"/><path d="M11 8h1.2"/>',
    search: '<circle cx="7" cy="7" r="4.3"/><path d="M10.3 10.3 14 14"/>',
    chevR: '<path d="M6 3.5 10.5 8 6 12.5"/>', chevD: '<path d="M3.5 6 8 10.5 12.5 6"/>', chevU: '<path d="M3.5 10 8 5.5 12.5 10"/>',
    check: '<path d="M3 8.5 6.5 12 13 4.5"/>',
    gear: '<circle cx="8" cy="8" r="2.3"/><path d="M8 1.6v2M8 12.4v2M1.6 8h2M12.4 8h2M3.5 3.5l1.4 1.4M11.1 11.1l1.4 1.4M3.5 12.5l1.4-1.4M11.1 4.9l1.4-1.4"/>',
    brush: '<path d="M10.5 2.5l3 3-6 6-3-3z"/><path d="M4.5 8.5c-2 1-1.5 3.5-3 5 2.5.5 5-.5 6-2"/>',
    trash: '<path d="M3 4.5h10M6 4.5v-2h4v2M4.2 4.5l.6 9h6.4l.6-9M6.8 7v4M9.2 7v4"/>',
    clock: '<circle cx="8" cy="8" r="5.8"/><path d="M8 4.8V8l2.3 1.6"/>',
    bolt: '<path d="M9 1.5 3.5 9h4l-1 5.5L12.5 7h-4z"/>',
    grid: '<path d="M2 2h5v5H2zM9 2h5v5H9zM2 9h5v5H2zM9 9h5v5H9z"/>',
    city: '<path d="M1.5 14h13M3 14V8l2.5-1.5V14M7 14V3h3.5v11M12.5 14V7.5h-2"/>',
    galaxy: '<ellipse cx="8" cy="8" rx="6.2" ry="3.2"/><circle cx="8" cy="8" r="1.2"/>',
    refresh: '<path d="M13 8a5 5 0 1 1-1.5-3.5"/><path d="M13 2.5v3h-3"/>',
    x: '<path d="M3.5 3.5l9 9M12.5 3.5l-9 9"/>', min: '<path d="M3 8h10"/>', max: '<rect x="3.5" y="3.5" width="9" height="9"/>',
    lock: '<rect x="4" y="7.5" width="8" height="6" rx="1"/><path d="M5.5 7.5V5a2.5 2.5 0 0 1 5 0v2.5"/>',
    warn: '<path d="M8 2 14.5 13.5h-13z"/><path d="M8 6.5v3.5M8 11.8v.2"/>',
    info: '<circle cx="8" cy="8" r="6"/><path d="M8 7.2v4M8 4.8v.2"/>',
    shield: '<path d="M8 1.5l5 2v4c0 3.5-2.2 5.8-5 7-2.8-1.2-5-3.5-5-7v-4z"/>',
    copy: '<rect x="5.5" y="5.5" width="8" height="8" rx="1"/><path d="M3 10.5h-.5v-8h8V3"/>',
    open: '<path d="M9 2.5h4.5V7M13.5 2.5 7.5 8.5M11.5 9.5v4h-9v-9h4"/>',
    term: '<rect x="1.5" y="3" width="13" height="10" rx="1"/><path d="M4 6l2 2-2 2M8 10h3.5"/>',
    palette: '<path d="M8 1.8a6.2 6.2 0 1 0 0 12.4c1.2 0 1.6-.9 1.2-1.7-.5-1 .2-2 1.3-2h1.6c1.2 0 2.1-1 2.1-2.3 0-3.5-2.8-6.4-6.2-6.4z"/>',
    filter: '<path d="M2 3h12l-4.5 5.5V13l-3 1V8.5z"/>',
    play: '<path d="M5 3l8 5-8 5z"/>',
    more: '<circle cx="3.5" cy="8" r=".9"/><circle cx="8" cy="8" r=".9"/><circle cx="12.5" cy="8" r=".9"/>',
    sort: '<path d="M4 3v10M2 11l2 2 2-2M9 4h5M9 8h4M9 12h2.5"/>',
    spark: '<path d="M8 1.5l1.6 4.4 4.4 1.6-4.4 1.6L8 13.5l-1.6-4.4L2 7.5l4.4-1.6z"/>',
    undo: '<path d="M4 6h6a3.5 3.5 0 0 1 0 7H6M6.5 3.5 4 6l2.5 2.5"/>',
    user: '<circle cx="8" cy="5.5" r="2.5"/><path d="M3 14c.5-3 2.5-4.5 5-4.5s4.5 1.5 5 4.5"/>',
    chart: '<path d="M2 13.5h12M3.5 11l3-3.5 2.5 2 4-5"/>',
    box: '<path d="M2 5l6-3 6 3v6l-6 3-6-3z"/><path d="M2 5l6 3 6-3M8 8v6"/>',
    list: '<path d="M2 4h12M2 8h12M2 12h12"/>',
    back: '<path d="M13 8H3.5M7.5 4 3.5 8l4 4"/>',
    up: '<path d="M8 13V3.5M4 7.5l4-4 4 4"/>',
    q: '<path d="M6 6.2a2 2 0 1 1 3 1.7c-.7.4-1 .9-1 1.6M8 11.8v.2"/>',
    eye: '<path d="M1.5 8s2.5-4.5 6.5-4.5S14.5 8 14.5 8 12 12.5 8 12.5 1.5 8 1.5 8z"/><circle cx="8" cy="8" r="2"/>',
    data: '<ellipse cx="8" cy="4" rx="5" ry="2"/><path d="M3 4v8c0 1.1 2.2 2 5 2s5-.9 5-2V4M3 8c0 1.1 2.2 2 5 2s5-.9 5-2"/>',
  };
  const ic = (n, cls = '') => `<svg class="ic ${cls}" viewBox="0 0 16 16">${P[n] || ''}</svg>`;

  // ───── controls ─────
  const btn = (t, o = {}) => `<span class="btn ${o.k || ''}" style="${o.w ? `width:${o.w}px;` : ''}${o.s || ''}">${o.i ? ic(o.i) : ''}${t}${o.dd ? ic('chevD') : ''}</span>`;
  const dd = (t, w, s = '') => `<span class="dd" style="width:${w}px;${s}"><span>${t}</span>${ic('chevD')}</span>`;
  const fld = (t, w, o = {}) => `<span class="fld ${o.val ? 'val' : ''} ${o.focus ? 'focus' : ''}" style="width:${w}px;${o.s || ''}">${o.i ? ic(o.i) : ''}<span class="gr el">${t}</span>${o.end || ''}</span>`;
  const chk = st => st === 'lock' ? `<span class="chk lock">${ic('lock')}</span>` : `<span class="chk ${st || ''}">${st === 'on' ? ic('check') : ''}</span>`;
  const tog = on => `<span class="tog ${on ? 'on' : ''}"></span>`;
  const chip = (t, cls = '') => `<span class="chip ${cls}">${t}</span>`;
  const badge = (t, cls = '') => `<span class="badge ${cls}">${t}</span>`;
  const dot = k => `<span class="dot ${k}"></span>`;
  const seg = (items, on, s = '') => `<span class="seg" style="${s}">${items.map((t, i) => `<span class="${i === on ? 'on' : ''}">${t}</span>`).join('')}</span>`;
  const menu = (x, y, items, w, s = '') => `<div class="menu" style="left:${x}px;top:${y}px;${w ? `width:${w}px;` : ''}${s}">${items.map(m => m === '-' ? '<div class="sep"></div>' :
    `<div class="mi ${m.on ? 'on' : ''} ${m.red ? 'red' : ''}">${m.ck !== undefined ? `<span class="ck">${m.ck ? ic('check') : ''}</span>` : ''}${m.i ? ic(m.i) : ''}<span class="gr">${m.t}</span>${m.k ? `<span class="kbd">${m.k}</span>` : ''}${m.sub ? ic('chevR', 't2') : ''}</div>`).join('')}</div>`;
  const logo = (big = '') => `<span class="logo ${big}"><i style="height:28%"></i><i style="height:50%"></i><i style="height:38%"></i><i style="height:60%"></i><i style="height:32%"></i></span>`;

  // ───── the example scan ─────
  const TY = { mp4: ['#F08A1C', 'MP4 video'], pak: ['#D4D41A', 'Game package'], dll: ['#2FB344', 'Application extension'], vhdx: ['#D9278F', 'Virtual disk'],
    jpg: ['#1E8FE0', 'JPEG picture'], exe: ['#8B3FD9', 'Application'], zip: ['#7A6FE8', 'Compressed folder'], iso: ['#E01FA8', 'Disc image'],
    sys: ['#E02828', 'System file'], psd: ['#8FA02E', 'Photoshop picture'], log: ['#19B8A6', 'Log file'], rlib: ['#C9722E', 'Rust library'] };
  const DISK = [
    ['Users', 386.2, [['Videos', 96.4, 'mp4 mp4 mp4 zip'], ['AppData', 88.7, 'vhdx dll log exe vhdx'], ['Pictures', 61.2, 'jpg jpg psd'], ['Downloads', 52.3, 'zip iso exe mp4'], ['Documents', 44.1, 'psd zip jpg'], ['Dev', 31.8, 'rlib rlib exe dll'], ['Public', 11.7, 'mp4 jpg']]],
    ['Program Files', 148.9, [['Microsoft Visual Studio', 41.2, 'dll dll exe'], ['Autodesk', 33.6, 'dll exe'], ['Adobe', 28.4, 'dll exe psd'], ['SOLIDWORKS Corp', 21.9, 'dll'], ['dotnet', 12.6, 'dll'], ['Other', 11.2, 'dll exe']]],
    ['Games', 121.3, [['Cyberpunk 2077', 71.3, 'pak pak pak'], ['Hades II', 22.4, 'pak'], ['Factorio', 14.8, 'pak zip'], ['Shaders', 12.8, 'pak log']]],
    ['Windows', 41.7, [['WinSxS', 14.9, 'dll dll sys'], ['System32', 12.3, 'dll exe sys'], ['Installer', 8.1, 'exe zip'], ['SoftwareDistribution', 6.4, 'zip log']]],
    ['ProgramData', 38.4, [['Docker', 18.9, 'vhdx'], ['Package Cache', 11.3, 'exe zip'], ['Microsoft', 8.2, 'dll log']]],
    ['Program Files (x86)', 31.6, [['Steam', 17.2, 'dll pak'], ['Microsoft', 9.1, 'dll exe'], ['Common Files', 5.3, 'dll']]],
    ['pagefile.sys', 16.0, null, 'sys'], ['hiberfil.sys', 12.7, null, 'sys'],
    ['Dev', 4.7, [['sprawl', 4.7, 'rlib exe']]],
  ];
  const TREE = [
    { d: 0, o: 1, drv: 1, n: 'C:', x: '[C:] Local Disk', pc: 100, sz: '801.5 GiB', al: '803.9 GiB', it: '1,481,013', fi: '1,284,611', ow: '' },
    { d: 1, o: 1, n: 'Users', pc: 48.2, sz: '386.2 GiB', al: '387.4 GiB', it: '612,480', fi: '548,112', ow: 'You' },
    { d: 2, o: 0, n: 'Ada', pc: 97.0, sz: '374.5 GiB', al: '375.6 GiB', it: '598,304', fi: '535,870', ow: 'You' },
    { d: 2, o: 0, n: 'Public', pc: 3.0, sz: '11.7 GiB', al: '11.8 GiB', it: '14,176', fi: '12,242', ow: 'You' },
    { d: 1, o: 0, n: 'Program Files', pc: 18.6, sz: '148.9 GiB', al: '149.8 GiB', it: '402,118', fi: '361,204', ow: 'Applications' },
    { d: 1, o: 0, n: 'Games', pc: 15.1, sz: '121.3 GiB', al: '121.4 GiB', it: '9,402', fi: '8,870', ow: 'Steam' },
    { d: 1, o: 0, n: 'Windows', pc: 5.2, sz: '41.7 GiB', al: '39.2 GiB', it: '298,551', fi: '241,090', ow: 'Windows', dim: 1 },
    { d: 1, o: 0, n: 'ProgramData', pc: 4.8, sz: '38.4 GiB', al: '38.6 GiB', it: '61,877', fi: '52,340', ow: 'Applications', dim: 1 },
    { d: 1, o: 0, n: 'Program Files (x86)', pc: 3.9, sz: '31.6 GiB', al: '31.9 GiB', it: '88,214', fi: '79,406', ow: 'Applications' },
    { d: 1, f: 1, n: 'pagefile.sys', pc: 2.0, sz: '16.0 GiB', al: '16.0 GiB', it: '', fi: '', ow: 'Windows', dim: 1 },
    { d: 1, f: 1, n: 'hiberfil.sys', pc: 1.6, sz: '12.7 GiB', al: '12.7 GiB', it: '', fi: '', ow: 'Windows', dim: 1 },
    { d: 1, o: 0, n: 'Dev', pc: 0.6, sz: '4.7 GiB', al: '4.8 GiB', it: '8,371', fi: '7,589', ow: 'You' },
    { d: 1, o: 0, n: '$Recycle.Bin', pc: 0.1, sz: '612.4 MiB', al: '613.0 MiB', it: '214', fi: '198', ow: 'Windows', dim: 1 },
  ];
  const TYPES = [['mp4', 17.9, '143.5 GiB', '2,114'], ['pak', 11.8, '94.6 GiB', '1,902'], ['dll', 9.6, '76.9 GiB', '48,220'], ['vhdx', 7.4, '59.3 GiB', '4'],
    ['jpg', 6.1, '48.9 GiB', '61,507'], ['exe', 5.2, '41.7 GiB', '9,884'], ['zip', 4.4, '35.3 GiB', '1,260'], ['sys', 3.9, '31.3 GiB', '1,411'],
    ['iso', 3.8, '30.5 GiB', '9'], ['psd', 2.6, '20.8 GiB', '388'], ['log', 1.3, '10.4 GiB', '22,870'], ['rlib', 1.1, '8.8 GiB', '14,203'], ['', 0.9, '7.2 GiB', '3,340']];

  // ───── shared window parts ─────
  const titleBar = (title, o = {}) => `<div class="tb">${logo()}${o.menus
    ? `<span class="sb" style="color:var(--t1);font-size:13px">Sprawl</span><span class="tbm">${['File', 'Options', 'Help'].map(m => `<span class="${o.open === m ? 'on' : ''}">${m}${ic('chevD')}</span>`).join('')}</span><span class="gr el" style="text-align:center;padding-right:120px">${title}</span>`
    : `<span>${title}</span>`}<span class="cap"><span>${ic('min')}</span><span>${ic('max')}</span><span>${ic('x')}</span></span></div>`;
  const menuBar = open => `<div class="mb">${['File', 'Options', 'Help'].map(m => `<span class="${open === m ? 'on' : ''}">${m}</span>`).join('')}</div>`;
  const header = (o = {}) => `<div class="hd">
    <div class="card" style="width:380px"><div class="fx"><span class="t2 s14">Select:</span>${dd('[C:] Local Disk', 212)}${o.scanning ? btn('Stop', { i: 'x', w: 78 }) : btn('Scan', { k: 'pri', i: 'search', w: 78 })}</div>
      <div class="s12 t2 el" style="margin:10px 0 7px">${o.status || 'Scan complete in 4.21 seconds (file table)'}</div><div class="dbar" style="height:3px"><i style="width:${o.prog || 100}%"></i></div></div>
    <div class="card gr facts"><span class="t3">Scanned:</span><span class="sb t0 el">C:\\</span>
      <span></span><span class="fx t2" style="gap:14px"><span>801.5 GiB</span><span class="tf">·</span><span>1,284,611 files, 196,402 folders</span><span class="tf">·</span><span>0 unreadable</span><span class="tf">·</span><span>read in 4.21 s (file table)</span><span class="lnk">Details</span>${ic('refresh', 'tl')}</span>
      <span class="t3">Drive C:</span><span class="fx t2" style="gap:14px"><span>929.1 GiB</span><span class="tf">·</span><span>801.5 GiB used (86.3%)</span><span class="tf">·</span><span>127.6 GiB free (13.7%)</span><span class="dbar gr"><i style="width:86.3%"></i></span></span></div>
    ${o.nobrand ? '' : `<div class="card fx" style="width:205px;gap:14px;padding-left:16px">${logo('big')}<span><span class="s17 sb t0">Sprawl</span> <span class="t3">1.0.16</span><br><span class="s12 t3">Disk space analyser</span></span></div>`}
  </div>`;
  const TABS = [['Tree View'], ['File View'], ['Advisor', 14], ['Cleaners', 11], ['Search', 0, 'search']];
  const tabRow = (on, o = {}) => `<div class="tabs">${TABS.map(([t, n, i]) => `<span class="tab ${t === on ? 'on' : ''}">${i ? ic(i) : ''}${t}${n ? badge(n, t === on ? '' : 'mut') : ''}</span>`).join('')}
    <span class="gr"></span>${o.busy ? `<span class="btn sub" style="width:250px;justify-content:flex-start;border-color:var(--line1)"><span class="ring"></span><span class="gr el">${o.busy}</span>${badge('2', 'mut')}</span>` : ''}
    ${o.nofilter ? '' : fld('Filter: *.mp4;&nbsp; node_modules;&nbsp; *\\cache\\*', 340, { s: 'height:32px' })}</div>`;

  const fileIc = r => r.drv ? ic('drive', 'tl') : r.f ? ic('file', 'fic f') : ic('folder', 'fic');
  function treePane(o = {}) {
    const wide = o.wide, sel = o.sel == null ? 0 : o.sel;
    const cols = wide ? `<span class="r" style="width:84px">Items</span><span class="r" style="width:84px">Files</span><span style="width:120px">Owner</span>` : '';
    return `<div class="pane"><div class="th"><span class="n">Folder</span><span style="width:118px;text-align:center">% of Parent</span><span class="r" style="width:92px">Size ${ic('chevD', 'inl')}</span><span class="r" style="width:92px">Allocated</span>${cols}</div>
      ${TREE.map((r, i) => `<div class="tr ${i === sel ? 'sel' : ''} ${i === o.hov ? 'hov' : ''}"><span class="n" style="padding-left:${6 + r.d * 18}px">${r.f ? '<span style="width:11px"></span>' : ic(r.o ? 'chevD' : 'chevR', 't3')}${fileIc(r)}<span class="el ${r.dim ? 't3' : ''}">${r.n}${r.x ? ` <span class="t3">&nbsp;·&nbsp; ${r.x}</span>` : ''}</span></span>
        <span class="pc" style="width:106px;margin:0 6px"><i style="width:${r.pc}%"></i><em>${r.pc.toFixed(1)} %</em></span><span class="r tn" style="width:92px">${r.sz}</span><span class="r tn" style="width:92px">${r.al}</span>
        ${wide ? `<span class="r tn" style="width:84px">${r.it}</span><span class="r tn" style="width:84px">${r.fi}</span><span class="t2" style="width:120px">${r.ow}</span>` : ''}</div>`).join('')}</div>`;
  }
  function typesPane(o = {}) {
    return `<div class="pane"><div class="th"><span style="width:22px"></span><span class="n">Extension</span>${o.wide ? '<span style="width:170px">File Type</span>' : ''}<span style="width:96px;text-align:center">Percent</span><span class="r" style="width:86px">Size ${ic('chevD', 'inl')}</span><span class="r" style="width:66px">Files</span></div>
      ${TYPES.map(([e, pc, sz, n]) => `<div class="tr"><span style="width:22px;padding:0 5px"><i class="sw12" style="display:block;background:${e ? TY[e][0] : '#8A8F9C'}"></i></span><span class="n">${e ? '.' + e : '<span class="t3">(none)</span>'}</span>${o.wide ? `<span class="t2" style="width:170px">${e ? TY[e][1] : 'File'}</span>` : ''}
        <span class="pc" style="width:84px;margin:0 6px"><i style="width:${pc * 3}%"></i><em>${pc.toFixed(1)} %</em></span><span class="r tn" style="width:86px">${sz}</span><span class="r tn" style="width:66px">${n}</span></div>`).join('')}</div>`;
  }
  const legend = () => `<div class="legend">${['mp4', 'pak', 'dll', 'vhdx', 'jpg', 'exe'].map(e => `<span><i class="sw12" style="background:${TY[e][0]}"></i>.${e}</span>`).join('')}</div>`;
  const mapBar = (on, o = {}) => `<div class="mapbar">${seg([ic('grid') + 'Treemap', ic('city') + 'City', ic('galaxy') + 'Galaxy', ic('grid') + 'More views' + ic('chevD', 'inl'), 'Colour: Types' + ic('chevD', 'inl')].concat(o.notweaks ? [] : [ic('palette') + 'Tweaks']), on)}
    <span class="gr el t2 s12" style="text-align:center">${o.path || 'C:\\Users\\Ada\\Videos\\2026 &nbsp;(41.8 GiB)'}</span>${btn(ic('clock') + 'History', { k: o.hist ? 'on' : '' , s: 'height:26px;font-size:12.5px' })}</div>`;
  const mapBox = (kind, h, inner = '', s = '') => `<div class="map" style="height:${h}px;${s}"><canvas data-map="${kind}"></canvas>${inner}</div>`;
  const foot = (l, r) => `<div class="foot"><span class="gr el">${l}</span><span>${r}</span></div>`;
  const TIP = 'Tip: Options &gt; Restart as Administrator reads the file table directly, which is much faster on big drives.';

  // ───── map painters ─────
  function rng(seed) { let a = seed >>> 0; return () => { a |= 0; a = a + 0x6D2B79F5 | 0; let t = Math.imul(a ^ a >>> 15, 1 | a); t = t + Math.imul(t ^ t >>> 7, 61 | t) ^ t; return ((t ^ t >>> 14) >>> 0) / 4294967296; }; }
  function squarify(items, x, y, w, h) {
    const total = items.reduce((s, i) => s + i.v, 0); if (!total || w <= 0 || h <= 0) { items.forEach(i => { i.x = x; i.y = y; i.w = 0; i.h = 0; }); return; }
    const scale = w * h / total; let i = 0;
    while (i < items.length) {
      const short = Math.min(w, h); const row = []; let sum = 0, best = Infinity, mx = 0, mn = Infinity, j = i;
      while (j < items.length) {
        const a = items[j].v * scale, ns = sum + a, nmx = Math.max(mx, a), nmn = Math.min(mn, a);
        const worst = Math.max(short * short * nmx / (ns * ns), ns * ns / (short * short * nmn));
        if (worst > best) break; best = worst; sum = ns; mx = nmx; mn = nmn; row.push(items[j]); j++;
      }
      const thick = sum / short; let off = 0;
      for (const it of row) { const len = it.v * scale / thick;
        if (w >= h) { it.x = x; it.y = y + off; it.w = thick; it.h = len; } else { it.x = x + off; it.y = y; it.w = len; it.h = thick; } off += len; }
      if (w >= h) { x += thick; w -= thick; } else { y += thick; h -= thick; } i = j;
    }
  }
  function buildDisk(seed) {
    const r = rng(seed);
    return DISK.map(([name, v, subs, t]) => ({ name, v, c: t ? TY[t][0] : null, kids: subs && subs.map(([sn, sv, mix]) => {
      const m = mix.split(' '), n = Math.round(7 + Math.sqrt(sv) * 6.5); let files = [], tot = 0;
      for (let k = 0; k < n; k++) { const w = Math.pow(1 - r() * .97, -0.85); files.push({ v: w, c: TY[m[Math.floor(r() * m.length)]][0] }); tot += w; }
      files.forEach(f => f.v = f.v / tot * sv); files.sort((a, b) => b.v - a.v);
      return { name: sn, v: sv, files, n };
    }) }));
  }
  function tile(ctx, f, cushion) {
    if (f.w < .8 || f.h < .8) return; ctx.fillStyle = f.c; ctx.fillRect(f.x, f.y, f.w, f.h);
    if (cushion && f.w > 3 && f.h > 3) {
      const g = ctx.createRadialGradient(f.x + f.w * .38, f.y + f.h * .34, 0, f.x + f.w * .5, f.y + f.h * .5, Math.max(f.w, f.h) * .78);
      g.addColorStop(0, 'rgba(255,255,255,.44)'); g.addColorStop(.45, 'rgba(255,255,255,0)'); g.addColorStop(1, 'rgba(0,0,0,.36)');
      ctx.fillStyle = g; ctx.fillRect(f.x, f.y, f.w, f.h);
    }
    ctx.strokeStyle = 'rgba(0,0,0,.5)'; ctx.lineWidth = 1; ctx.strokeRect(f.x + .5, f.y + .5, Math.max(0, f.w - 1), Math.max(0, f.h - 1));
  }
  function fitText(ctx, t, maxw) { if (ctx.measureText(t).width <= maxw) return t; while (t.length > 2 && ctx.measureText(t + '…').width > maxw) t = t.slice(0, -1); return t.length > 2 ? t + '…' : ''; }
  function paintNested(ctx, W, H, o) {
    const tops = buildDisk(o.seed || 7); squarify(tops, 0, 0, W, H);
    for (const t of tops) {
      ctx.fillStyle = o.frame; ctx.fillRect(t.x, t.y, t.w, t.h);
      const b = o.band, ix = t.x + 2, iy = t.y + b, iw = t.w - 4, ih = t.h - b - 2;
      if (t.kids) { squarify(t.kids, ix, iy, iw, ih); for (const s of t.kids) { squarify(s.files, s.x + 1, s.y + 1, s.w - 2, s.h - 2); for (const f of s.files) tile(ctx, f, o.cushion); } }
      else tile(ctx, { x: ix, y: iy, w: iw, h: ih, c: t.c }, o.cushion);
      if (o.labels) { ctx.font = `600 ${o.fs}px "Segoe UI",sans-serif`; ctx.fillStyle = o.ink; ctx.textBaseline = 'middle';
        const s = fitText(ctx, `${t.name}\\ (${t.v.toFixed(1)} GiB)`, t.w - 10); if (s) ctx.fillText(s, t.x + 6, t.y + b / 2 + 1); }
    }
    return tops;
  }
  function paintTilt(ctx, W, H, dpr, c) {
    const sw = W, sh = Math.round(H * 1.85), src = document.createElement('canvas'); src.width = sw; src.height = sh;
    const band = 19 * dpr, tops = paintNested(src.getContext('2d'), sw, sh, { frame: c.frame, band, cushion: true });
    const a = .79, bw = W * .955, cx = W / 2, y0 = Math.round(H * .105), PH = Math.round(H * .70), th = Math.round(H * .035);
    const glow = ctx.createRadialGradient(cx, y0, 0, cx, y0, W * .42); glow.addColorStop(0, c.glow); glow.addColorStop(1, 'rgba(0,0,0,0)'); ctx.fillStyle = glow; ctx.fillRect(0, 0, W, H);
    const vOf = yn => { const s = a + (1 - a) * yn; return (1 / a - 1 / s) / (1 / a - 1); };
    for (let dy = 0; dy < PH; dy++) { const yn = (dy + .5) / PH, s = a + (1 - a) * yn, v = vOf(yn), v2 = vOf(Math.min(1, (dy + 1.5) / PH));
      ctx.drawImage(src, 0, Math.min(sh - 1, v * sh), sw, Math.max(1, (v2 - v) * sh), cx - bw * s / 2, y0 + dy, bw * s, 1.05); }
    ctx.drawImage(src, 0, sh - 2, sw, 1, cx - bw / 2, y0 + PH, bw, th); ctx.fillStyle = 'rgba(0,0,0,.6)'; ctx.fillRect(cx - bw / 2, y0 + PH, bw, th);
    const mh = Math.round(H * .11);
    for (let dy = 0; dy < mh; dy++) { ctx.globalAlpha = c.mirror * (1 - dy / mh); ctx.drawImage(src, 0, sh - 1 - dy * 2.2, sw, 2, cx - bw / 2, y0 + PH + th + dy, bw, 1.05); }
    ctx.globalAlpha = 1; ctx.font = `600 ${11.5 * dpr}px "Segoe UI",sans-serif`; ctx.textBaseline = 'middle';
    for (const t of tops) { const s = 1 / (1 / a - ((t.y + band / 2) / sh) * (1 / a - 1)), yn = (s - a) / (1 - a), x = cx + ((t.x + 5 * dpr) / sw - .5) * bw * s, y = y0 + yn * PH;
      const txt = fitText(ctx, `${t.name}\\ (${t.v.toFixed(1)} GiB)`, t.w / sw * bw * s - 12 * dpr); if (!txt) continue;
      ctx.shadowColor = 'rgba(0,0,0,.9)'; ctx.shadowBlur = 4 * dpr; ctx.fillStyle = '#fff'; ctx.fillText(txt, x, y + 1); ctx.shadowBlur = 0; }
  }
  function paintCity(ctx, W, H, dpr, c) {
    const r = rng(11), GW = 100, GH = 26, th = .30, cs = Math.cos(th), sn = Math.sin(th), k = W * .66 / (GW * cs + GH * sn), tilt = .30, kz = k * .5, TOP = 12;
    const dep = (GW * sn + GH * cs) * k * tilt, ox = (W - (GW * cs + GH * sn) * k) / 2 + GH * sn * k, oy = (H - dep - TOP * kz) / 2 + TOP * kz - 8 * dpr;
    const pt = (x, y, z) => [ox + (x * cs - y * sn) * k, oy + (x * sn + y * cs) * k * tilt - z * kz];
    const quad = (p, fill, stroke) => { ctx.beginPath(); ctx.moveTo(p[0][0], p[0][1]); for (let i = 1; i < 4; i++) ctx.lineTo(p[i][0], p[i][1]); ctx.closePath(); ctx.fillStyle = fill; ctx.fill(); if (stroke) { ctx.strokeStyle = stroke; ctx.lineWidth = dpr; ctx.stroke(); } };
    const tops = buildDisk(7); squarify(tops, 0, 0, GW, GH); let bl = [];
    quad([pt(-2, -2, 0), pt(GW + 2, -2, 0), pt(GW + 2, GH + 2, 0), pt(-2, GH + 2, 0)], c.ground);
    for (const t of tops) { const subs = t.kids || [{ v: t.v, n: 3 }]; squarify(subs, t.x + .9, t.y + .9, t.w - 1.8, t.h - 1.8);
      for (const s of subs) bl.push({ x0: s.x + .35, y0: s.y + .35, x1: s.x + s.w - .35, y1: s.y + s.h - .35, h: 1.2 + Math.min(TOP - 1.2, Math.sqrt(s.n) * .9 + r() * 3.2) }); }
    bl = bl.filter(b => b.x1 - b.x0 >= .6 && b.y1 - b.y0 >= .6);
    const before = (a, b) => a.y1 <= b.y0 + .01 ? true : b.y1 <= a.y0 + .01 ? false : a.x1 <= b.x0 + .01, order = [];
    while (bl.length) { let i = bl.findIndex(x => !bl.some(y => y !== x && before(y, x))); if (i < 0) i = 0; order.push(bl.splice(i, 1)[0]); }
    for (const b of order) {
      quad([pt(b.x0, b.y1, 0), pt(b.x1, b.y1, 0), pt(b.x1, b.y1, b.h), pt(b.x0, b.y1, b.h)], c.wallL); quad([pt(b.x1, b.y0, 0), pt(b.x1, b.y1, 0), pt(b.x1, b.y1, b.h), pt(b.x1, b.y0, b.h)], c.wallR);
      for (const [f, len] of [[0, b.x1 - b.x0], [1, b.y1 - b.y0]]) { const nc = Math.floor(len / .62), nr = Math.floor((b.h - .5) / 1.05);
        for (let i = 0; i < nc; i++) for (let j = 0; j < nr; j++) { if (r() > .72) continue; const u = (i + .5) / nc, z = (j + .75) * 1.05;
          const p = f === 0 ? pt(b.x0 + u * (b.x1 - b.x0), b.y1, z) : pt(b.x1, b.y0 + u * (b.y1 - b.y0), z); ctx.fillStyle = r() > .3 ? c.lit : c.lit2; ctx.fillRect(p[0] - dpr * .9, p[1] - dpr * .9, dpr * 1.8, dpr * 1.8); } }
      quad([pt(b.x0, b.y0, b.h), pt(b.x1, b.y0, b.h), pt(b.x1, b.y1, b.h), pt(b.x0, b.y1, b.h)], c.roof, c.edge); }
    ctx.font = `600 ${11.5 * dpr}px "Segoe UI",sans-serif`; ctx.textBaseline = 'middle'; let lastX = -1e9;
    for (const t of tops) { if (t.y + t.h < GH - .5) continue; const p = pt(t.x + .6, GH + 3.2, 0), txt = `${t.name}\\ (${t.v.toFixed(1)} GiB)`; if (p[0] < lastX + 14 * dpr) continue; lastX = p[0] + ctx.measureText(txt).width;
      ctx.shadowColor = 'rgba(0,0,0,.9)'; ctx.shadowBlur = 4 * dpr; ctx.fillStyle = '#fff'; ctx.fillText(txt, p[0], p[1]); ctx.shadowBlur = 0; }
  }
  function paintOne(ctx, W, H, dpr, c) { // the toolkit's treemap module: one level, flat tiles, a Rest tile
    const items = DISK.slice(0, 8).map(([name, v, subs, t]) => ({ name, v, c: TY[t || subs[0][2].split(' ')[0]][0] })); items.push({ name: 'Rest · 2 items', v: 5.3, rest: 1 });
    squarify(items, 0, 0, W, H); const g = 3 * dpr;
    for (const t of items) { const x = t.x + g / 2, y = t.y + g / 2, w = t.w - g, h = t.h - g; if (w < 2 || h < 2) continue;
      ctx.beginPath(); ctx.roundRect(x, y, w, h, 4 * dpr);
      if (t.rest) { ctx.fillStyle = c.rest; ctx.fill(); ctx.save(); ctx.clip(); ctx.strokeStyle = c.hatch; ctx.lineWidth = dpr; for (let k = -h; k < w; k += 7 * dpr) { ctx.beginPath(); ctx.moveTo(x + k, y + h); ctx.lineTo(x + k + h, y); ctx.stroke(); } ctx.restore(); }
      else { ctx.globalAlpha = c.tileA; ctx.fillStyle = t.c; ctx.fill(); ctx.globalAlpha = 1; ctx.strokeStyle = t.c; ctx.lineWidth = dpr; ctx.stroke(); }
      if (w > 74 * dpr && h > 34 * dpr) { ctx.textBaseline = 'top'; ctx.fillStyle = c.ink; ctx.font = `600 ${12.5 * dpr}px "Segoe UI",sans-serif`; ctx.fillText(fitText(ctx, t.name, w - 16 * dpr), x + 8 * dpr, y + 7 * dpr);
        ctx.fillStyle = c.ink2; ctx.font = `${11.5 * dpr}px "Segoe UI",sans-serif`; ctx.fillText(`${t.v.toFixed(1)} GiB · ${(t.v / 8.015).toFixed(1)} %`, x + 8 * dpr, y + 24 * dpr); }
      else if (w > 20 * dpr && h > 60 * dpr) { ctx.save(); ctx.translate(x + w / 2 + 4 * dpr, y + h - 8 * dpr); ctx.rotate(-Math.PI / 2); ctx.fillStyle = c.ink; ctx.textBaseline = 'alphabetic'; ctx.font = `600 ${11.5 * dpr}px "Segoe UI",sans-serif`; ctx.fillText(fitText(ctx, t.name, h - 14 * dpr), 0, 0); ctx.restore(); }
    }
  }
  function paintMaps(root) {
    const light = document.body.dataset.mock === 'light';
    root.querySelectorAll('canvas[data-map]').forEach(cv => {
      const box = cv.parentElement, w = box.clientWidth, h = box.clientHeight, dpr = Math.min(2, window.devicePixelRatio || 1);
      if (!w || !h) return; cv.width = Math.round(w * dpr); cv.height = Math.round(h * dpr); const ctx = cv.getContext('2d'), W = cv.width, H = cv.height, kind = cv.dataset.map;
      if (kind === 'tilt') paintTilt(ctx, W, H, dpr, { frame: light ? '#3B4050' : '#1B1E28', glow: light ? 'rgba(255,255,255,.75)' : 'rgba(120,130,170,.20)', mirror: light ? .10 : .22 });
      else if (kind === 'flat') paintNested(ctx, W, H, { frame: light ? '#3B4050' : '#1B1E28', band: 18 * dpr, cushion: true, labels: true, fs: 11.5 * dpr, ink: '#fff' });
      else if (kind === 'city') paintCity(ctx, W, H, dpr, light ? { ground: '#C3C8D6', wallL: '#8D97AB', wallR: '#A3ACBE', roof: '#DCE5EA', edge: '#5F8D95', lit: '#FFFBE0', lit2: '#E8F7FA' } : { ground: '#12141B', wallL: '#090C11', wallR: '#0D1218', roof: '#1E3238', edge: '#5F8D95', lit: '#D8F6FF', lit2: '#7FD0E0' });
      else if (kind === 'one') paintOne(ctx, W, H, dpr, light ? { tileA: .22, ink: '#1B1B1B', ink2: '#555', rest: '#E0E0E0', hatch: '#B5B5B5' } : { tileA: .30, ink: '#F2F2F2', ink2: '#BDBDBD', rest: '#2A2A2A', hatch: '#4A4A4A' });
    });
  }

  // ───── figures ─────
  const defs = {}, figs = [];
  function mount(fig) {
    const def = defs[fig.dataset.screen]; if (!def) return;
    const states = def.states || [['', '']]; let cur = states[0][0];
    const head = fig.querySelector('.fighead'), stage = document.createElement('div'), notes = document.createElement('ol'), bar = document.createElement('div');
    stage.className = 'stage'; notes.className = 'notes'; bar.className = 'states';
    if (states.length > 1) { bar.setAttribute('role', 'group'); bar.setAttribute('aria-label', 'What the mockup shows');
      states.forEach(([id, label]) => { const b = document.createElement('button'); b.type = 'button'; b.textContent = label; b.dataset.s = id; b.addEventListener('click', () => { cur = id; draw(); }); bar.appendChild(b); }); head.appendChild(bar); }
    fig.appendChild(stage); fig.appendChild(notes);
    function draw() {
      const out = def.render(cur); bar.querySelectorAll('button').forEach(b => b.setAttribute('aria-pressed', b.dataset.s === cur));
      stage.style.setProperty('--wh', (out.h || 860) + 'px');
      const pins = out.pins || [];
      stage.innerHTML = `<div class="win ${out.cls || ''}" role="img" aria-label="${def.alt || 'Mockup of the Sprawl window'}">${out.html}${pins.map((p, i) => `<span class="pin ${p[2]}" style="left:${p[0] - 9}px;top:${p[1] - 9}px">${i + 1}</span>`).join('')}</div>`;
      notes.innerHTML = pins.map((p, i) => `<li><i class="${p[2]}">${i + 1}</i><span>${p[3]}</span></li>`).join('');
      paintMaps(stage);
    }
    const fit = () => stage.style.setProperty('--k', Math.min(1, stage.clientWidth / 1360).toFixed(4));
    new ResizeObserver(fit).observe(stage); fit(); draw(); figs.push(draw);
  }
  function start() {
    document.querySelectorAll('figure.mock').forEach(mount);
    document.querySelectorAll('.sw button').forEach(b => b.addEventListener('click', () => {
      const [k, v] = b.dataset.set.split(':'); document.body.dataset[k] = v;
      b.parentElement.querySelectorAll('button').forEach(x => x.setAttribute('aria-pressed', x === b));
      if (k === 'mock') figs.forEach(f => f());
    }));
  }
  return { ic, btn, dd, fld, chk, tog, chip, badge, dot, seg, menu, logo, titleBar, menuBar, header, tabRow, treePane, typesPane, legend, mapBar, mapBox, foot, TIP, TY, TREE, TYPES,
    screen: (id, def) => { defs[id] = def; }, start };
})();
