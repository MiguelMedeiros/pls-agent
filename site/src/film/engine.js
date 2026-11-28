/*
 * The scroll film on the home page: three characters act out a PLS deal.
 * Plain DOM and SVG on purpose: every frame is a pure function of scroll progress (p) and time (t).
 * Film.tsx renders the markup this file looks up by id.
 */
export function initFilm() {
  var dead = false, off = [], observers = [];
  function on(target, type, fn, opts) { target.addEventListener(type, fn, opts); off.push(function () { target.removeEventListener(type, fn, opts); }); }
  var svg = document.getElementById('svg');
  var film = document.getElementById('film');
  var reduced = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;

  /* ---------- math ---------- */
  function clamp(v, a, b) { a = a === undefined ? 0 : a; b = b === undefined ? 1 : b; return Math.min(b, Math.max(a, v)); }
  function lerp(a, b, t) { return a + (b - a) * t; }
  function prog(p, a, b) { return clamp((p - a) / (b - a)); }
  function eio(t) { return t < .5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2; }
  function eo(t) { return 1 - Math.pow(1 - t, 3); }

  /* ---------- colours ---------- */
  var C = { you: '#ff8a4c', maya: '#a78bfa', ana: '#e2e8f0', gold: '#f3c357', goldDk: '#b8862b', eye: '#0b141a', steel: '#2a3b57', steelDk: '#1b2638', door: '#364c70' };
  var BODY = 'M-40 40 C-46 -10 -34 -48 0 -48 C34 -48 46 -10 40 40 C40 50 32 54 24 54 H-24 C-32 54 -40 50 -40 40 Z';

  /* ---------- drawing ---------- */
  function shade(hex, k) {
    var n = parseInt(hex.slice(1), 16), r = Math.round((n >> 16 & 255) * k), g = Math.round((n >> 8 & 255) * k), b = Math.round((n & 255) * k);
    return 'rgb(' + r + ',' + g + ',' + b + ')';
  }
  function mouths(y, col, sw) {
    return '<path class="m m-happy" d="M-8 ' + (y - 3) + ' Q0 ' + (y + 5) + ' 8 ' + (y - 3) + '" fill="none" stroke="' + col + '" stroke-width="' + sw + '" stroke-linecap="round"></path>' +
      '<path class="m m-excited" d="M-10 ' + (y - 4) + ' Q0 ' + (y + 11) + ' 10 ' + (y - 4) + ' Z" fill="' + col + '"></path>' +
      '<ellipse class="m m-curious" cx="1" cy="' + (y + 1) + '" rx="3.4" ry="3.8" fill="' + col + '"></ellipse>' +
      '<ellipse class="m m-surprised" cx="0" cy="' + (y + 2) + '" rx="4.8" ry="6.2" fill="' + col + '"></ellipse>' +
      '<path class="m m-calm" d="M-6 ' + y + ' Q0 ' + (y + 3) + ' 6 ' + y + '" fill="none" stroke="' + col + '" stroke-width="' + sw + '" stroke-linecap="round"></path>';
  }
  function dotEyes(y, r, dx) {
    return '<g class="eyes"><circle cx="' + (-dx) + '" cy="' + y + '" r="' + r + '" fill="' + C.eye + '"></circle><circle cx="' + dx + '" cy="' + y + '" r="' + r + '" fill="' + C.eye + '"></circle>' +
      '<g class="gl"><circle cx="' + (-dx + 1.7) + '" cy="' + (y - 1.9) + '" r="' + (r * .36) + '" fill="#ffffff"></circle><circle cx="' + (dx + 1.7) + '" cy="' + (y - 1.9) + '" r="' + (r * .36) + '" fill="#ffffff"></circle></g></g>';
  }
  function refStripes(id, shape, y, h) {
    var s = '<clipPath id="clip-' + id + '">' + shape + '</clipPath><g clip-path="url(#clip-' + id + ')" fill="#1e293b">';
    for (var k = 0; k < 6; k++) s += '<rect x="' + (-37 + k * 13.5) + '" y="' + y + '" width="7" height="' + h + '"></rect>';
    return s + '</g>';
  }
  function bubbleWith(id, color, role, acc, face) {
    var d = role === 'maya' ? -1 : 1, dk = shade(color, .55), body = '<rect x="-42" y="-46" width="84" height="72" rx="26"';
    var s = '<path d="M' + (-20 * d) + ' 20 L' + (-30 * d) + ' 54 L' + (6 * d) + ' 24 Z" fill="' + color + '"></path>' + body + ' fill="' + color + '"></rect>' + body + ' fill="url(#sheen)"></rect>';
    if (role === 'ana') s += refStripes(id, body + '></rect>', 10, 16);
    var over = '';
    if (acc) {
      if (role === 'you') over += '<path d="M-10.5 13 L-1.5 17.5 L-10.5 22 Z M10.5 13 L1.5 17.5 L10.5 22 Z" fill="#1e293b" stroke="#1e293b" stroke-width="2" stroke-linejoin="round"></path><circle cx="0" cy="17.5" r="2.6" fill="#33466a"></circle>';
      else if (role === 'maya') s += '<path d="M8 -62 L12 -70" stroke="' + dk + '" stroke-width="4" stroke-linecap="round"></path><ellipse cx="5" cy="-50" rx="35" ry="13.5" transform="rotate(-9 5 -50)" fill="' + dk + '"></ellipse>';
      else over += '<g fill="rgba(255,255,255,.28)" stroke="#1e293b" stroke-width="2.8"><circle cx="-13" cy="-16" r="10.5"></circle><circle cx="13" cy="-16" r="10.5"></circle></g><path d="M-2.6 -16 H2.6" stroke="#1e293b" stroke-width="2.8"></path>';
    }
    if (face) {
      if (role === 'you') over += '<path d="M-20 -27 Q-14 -32.5 -7 -29 M7 -29 Q14 -32.5 20 -27" fill="none" stroke="' + C.eye + '" stroke-width="2.8" stroke-linecap="round"></path><g fill="' + shade(color, .62) + '"><circle cx="-25" cy="-5" r="1.7"></circle><circle cx="-20" cy="-2" r="1.7"></circle><circle cx="-28" cy="0" r="1.7"></circle><circle cx="25" cy="-5" r="1.7"></circle><circle cx="20" cy="-2" r="1.7"></circle><circle cx="28" cy="0" r="1.7"></circle></g>';
      else if (role === 'maya') over += '<path d="M-18 -20.5 L-23 -24 M-15.5 -22 L-18 -27 M18 -20.5 L23 -24 M15.5 -22 L18 -27" fill="none" stroke="' + C.eye + '" stroke-width="2.3" stroke-linecap="round"></path><g fill="#f472b6" opacity=".55"><ellipse cx="-27" cy="-4" rx="5.5" ry="3"></ellipse><ellipse cx="27" cy="-4" rx="5.5" ry="3"></ellipse></g>';
      else over += '<path d="M-18.5 -28 H-8.5 M8.5 -28 H18.5" fill="none" stroke="' + C.eye + '" stroke-width="2.6" stroke-linecap="round"></path>';
    }
    return { svg: s + dotEyes(-16, 5.6, 13) + mouths(1, C.eye, 3.2) + over, ey: -16 };
  }
  /* The face rig: .eyes (blink, look), .gl (glint), .m-* (moods). */
  var CASTS = { bubble: function (id, color, role) { return bubbleWith(id, color, role, true, true); } };
  function halo(id, color) {
    return '<radialGradient id="halo-' + id + '" cx="50%" cy="48%" r="50%"><stop offset="0%" stop-color="' + color + '" stop-opacity=".34"></stop><stop offset="100%" stop-color="' + color + '" stop-opacity="0"></stop></radialGradient>';
  }
  function keySVG(id, color) {
    return '<g id="' + id + '" opacity="0"><g class="shaft"><path d="M0 0 V-26 M0 -24 H8 M0 -16 H6" fill="none" stroke="' + color + '" stroke-width="5.5" stroke-linecap="round" stroke-linejoin="round"></path></g>' +
      '<rect x="-8.5" y="-14" width="17" height="28" rx="8.5" fill="' + color + '"></rect><rect x="-8.5" y="-14" width="17" height="28" rx="8.5" fill="url(#sheen)"></rect>' +
      '<circle cx="0" cy="6.5" r="3.4" fill="#070b14"></circle></g>';
  }
  function slotSVG(x, color, lit) {
    return '<circle id="' + lit + '" cx="' + x + '" cy="100" r="23" fill="' + color + '" opacity="0"></circle>' +
      '<circle cx="' + x + '" cy="100" r="15" fill="#070b14" stroke="' + color + '" stroke-width="3.5"></circle>' +
      '<circle cx="' + x + '" cy="97" r="3.6" fill="#33466a"></circle><path d="M' + (x - 2) + ' 98 L' + (x - 3.6) + ' 108 H' + (x + 3.6) + ' L' + (x + 2) + ' 98 Z" fill="#33466a"></path>';
  }
  function coinSVG(i) {
    return '<g id="coin' + i + '" opacity="0"><circle r="14" fill="' + C.gold + '" stroke="' + C.goldDk + '" stroke-width="2.5"></circle>' +
      '<path d="M-7 -6 A10 10 0 0 1 5 -9" fill="none" stroke="#fff3c4" stroke-width="2.4" stroke-linecap="round"></path>' +
      '<text x="0" y="5.5" text-anchor="middle" style="font:800 16px Inter,system-ui,sans-serif;fill:#7a5512">₿</text></g>';
  }
  var html = '<defs>' + halo('you', C.you) + halo('maya', C.maya) + halo('ana', C.ana) +
    '<radialGradient id="sheen" cx="34%" cy="22%" r="80%"><stop offset="0%" stop-color="#ffffff" stop-opacity=".24"></stop><stop offset="45%" stop-color="#ffffff" stop-opacity=".04"></stop><stop offset="100%" stop-color="#000000" stop-opacity=".16"></stop></radialGradient>' +
    '<radialGradient id="glow" cx="50%" cy="50%" r="50%"><stop offset="0%" stop-color="' + C.gold + '" stop-opacity=".95"></stop><stop offset="100%" stop-color="' + C.gold + '" stop-opacity="0"></stop></radialGradient>' +
    '</defs>';

  html += '<g id="safe">' +
    '<ellipse cx="0" cy="146" rx="128" ry="10" fill="#000000" opacity=".28"></ellipse>' +
    '<rect x="-98" y="126" width="36" height="16" rx="6" fill="' + C.steelDk + '"></rect><rect x="62" y="126" width="36" height="16" rx="6" fill="' + C.steelDk + '"></rect>' +
    '<g id="safeBody">' +
    '<rect x="-122" y="-132" width="244" height="264" rx="32" fill="' + C.steel + '"></rect><rect x="-122" y="-132" width="244" height="264" rx="32" fill="url(#sheen)"></rect>' +
    '<rect x="-36" y="-138" width="72" height="13" rx="6.5" fill="#070b14"></rect>' +
    '<g id="safeEyes"><ellipse cx="-24" cy="-98" rx="6" ry="7" fill="' + C.eye + '"></ellipse><ellipse cx="24" cy="-98" rx="6" ry="7" fill="' + C.eye + '"></ellipse>' +
    '<circle cx="-22" cy="-100.5" r="2" fill="#ffffff"></circle><circle cx="26" cy="-100.5" r="2" fill="#ffffff"></circle></g>' +
    '<rect x="-98" y="-66" width="196" height="138" rx="16" fill="#070b14"></rect>' +
    '<ellipse id="glowIn" cx="0" cy="6" rx="120" ry="92" fill="url(#glow)" opacity="0"></ellipse>' +
    '<text class="amt" id="amtIn" x="0" y="56" text-anchor="middle" opacity="0" style="font-size:25px">0 sats</text>' +
    '<g id="door"><rect x="-98" y="-66" width="196" height="138" rx="16" fill="' + C.door + '" stroke="' + C.steelDk + '" stroke-width="3"></rect>' +
    '<g id="doorFace"><rect x="-84" y="-52" width="168" height="110" rx="10" fill="none" stroke="#4a6491" stroke-width="2"></rect>' +
    '<rect x="-102" y="-44" width="9" height="26" rx="3" fill="' + C.steelDk + '"></rect><rect x="-102" y="24" width="9" height="26" rx="3" fill="' + C.steelDk + '"></rect>' +
    '<rect x="72" y="-18" width="8" height="42" rx="4" fill="#9fb0c9"></rect>' +
    '<text class="amt" id="amt" x="-8" y="16" text-anchor="middle">0</text>' +
    '<text class="lbl" id="lbl" x="-8" y="42" text-anchor="middle"></text></g></g>' +
    slotSVG(-64, C.you, 'litYou') + slotSVG(0, C.ana, 'litAna') + slotSVG(64, C.maya, 'litMaya') +
    '</g></g>';

  html += '<g id="ana"></g><g id="you"></g><g id="maya"></g>';
  html += '<text class="nm" id="nYou" text-anchor="middle">You</text><text class="rl" id="rYou" text-anchor="middle">the buyer</text>' +
    '<text class="nm" id="nMaya" text-anchor="middle">Ana</text><text class="rl" id="rMaya" text-anchor="middle">the designer</text>' +
    '<text class="nm" id="nAna" text-anchor="start" opacity="0">Leo</text><text class="rl" id="rAna" text-anchor="start" opacity="0">the referee you both chose</text>' +
    '<text class="zz" id="z1" opacity="0">z</text><text class="zz" id="z2" opacity="0">z</text><text class="bang" id="bang1" text-anchor="middle" opacity="0">!</text><text class="bang" id="bang2" text-anchor="middle" opacity="0">!</text>' +
    '<g id="rew" opacity="0"><rect x="-60" y="-17" width="120" height="34" rx="17" fill="#1c2a40" stroke="#33486b" stroke-width="2"></rect><path d="M-42 0 L-30 -8 V8 Z M-29 0 L-17 -8 V8 Z" fill="#f3c357"></path><text x="16" y="5" text-anchor="middle" style="font:700 13px Inter,system-ui,sans-serif;letter-spacing:.08em;fill:#eef2f7">REWIND</text></g>';
  html += '<g id="bubble"><path d="M-160 -27 H160 A18 18 0 0 1 178 -9 V9 A18 18 0 0 1 160 27 H16 L0 46 L-12 27 H-160 A18 18 0 0 1 -178 9 V-9 A18 18 0 0 1 -160 -27 Z" fill="#1c2a40" stroke="#33486b" stroke-width="2"></path>' +
    '<text class="say" id="say" x="-158" y="6"></text></g>';
  html += '<g id="card" opacity="0"><rect x="-24" y="-19" width="48" height="38" rx="7" fill="#ffffff" stroke="' + C.steelDk + '" stroke-width="2.5"></rect>' +
    '<circle cx="-9" cy="-6" r="5" fill="' + C.you + '"></circle><path d="M-19 13 L-5 -1 L4 7 L10 2 L19 13 Z" fill="' + C.maya + '"></path></g>';
  html += keySVG('kYou', C.you) + keySVG('kAna', C.ana) + keySVG('kMaya', C.maya);
  var i;
  for (i = 0; i < 6; i++) html += coinSVG(i);
  for (i = 0; i < 9; i++) html += '<circle id="ring' + i + '" r="10" fill="none" stroke-width="3" opacity="0"></circle>';
  for (i = 0; i < 16; i++) html += '<circle id="spark' + i + '" r="4" fill="' + C.gold + '" opacity="0"></circle>';
  svg.innerHTML = html;

  function $(id) { return document.getElementById(id); }
  var el = { you: $('you'), maya: $('maya'), ana: $('ana'), safe: $('safe'), safeBody: $('safeBody'), safeEyes: $('safeEyes'), door: $('door'), glow: $('glowIn'), amt: $('amt'), lbl: $('lbl'),
    bubble: $('bubble'), say: $('say'), card: $('card'), kYou: $('kYou'), kAna: $('kAna'), kMaya: $('kMaya'), z1: $('z1'), z2: $('z2'), nAna: $('nAna'), rAna: $('rAna'),
    head: $('head'), top: $('top'), meter: $('meter'), caps: [$('cap0'), $('cap1'), $('cap2'), $('cap3'), $('cap4'), $('cap5')] };
  var coins = [], rings = [], sparks = [];
  for (i = 0; i < 6; i++) coins.push($('coin' + i));
  for (i = 0; i < 9; i++) rings.push($('ring' + i));
  for (i = 0; i < 16; i++) sparks.push($('spark' + i));

  el.amtIn = $('amtIn'); el.doorFace = $('doorFace');

  /* ---------- cast ---------- */
  (function () {
    var h = '<g id="ana2"></g><g id="you2"></g><g id="maya2"></g>', cols = [shade(C.you, .86), shade(C.you, .86), shade(C.ana, .86), shade(C.ana, .86), shade(C.maya, .86), shade(C.maya, .86)];
    for (var k = 0; k < 6; k++) h += '<rect id="hd' + k + '" fill="' + cols[k] + '"></rect>';
    h += '<text class="zz" id="z3" opacity="0">z</text><text class="zz" id="z4" opacity="0">z</text>';
    for (k = 0; k < 14; k++) h += '<circle id="es' + k + '" r="4" opacity="0"></circle>';
    document.getElementById('svg2').innerHTML = h;
  })();
  var ROLES = ['ana', 'you', 'maya'];
  function buildCast(name) {
    ROLES.forEach(function (id) {
      var r = CASTS[name](id, C[id], id);
      el[id].innerHTML = '<ellipse cx="0" cy="2" rx="82" ry="88" fill="url(#halo-' + id + ')"></ellipse>' + r.svg;
      el[id].setAttribute('data-ey', r.ey);
      var r2 = CASTS[name](id + '-e', C[id], id), n2 = $(id + '2');
      n2.innerHTML = r2.svg;
      n2.setAttribute('data-ey', r2.ey);
    });
  }
  buildCast('bubble');

  /* ---------- layout (wide or tall) ---------- */
  var L;
  function put(node, x, y) { node.setAttribute('x', x); node.setAttribute('y', y); }
  function fit(bx, W, H, rt, rb, bias) {
    var k = Math.min(W / (bx.x1 - bx.x0), (rb - rt) / (bx.y1 - bx.y0), 2.2);
    var slack = (rb - rt) - (bx.y1 - bx.y0) * k;
    return { x: (bx.x0 + bx.x1) / 2 - W / k / 2, y: bx.y0 - (rt + slack * bias) / k, w: W / k, h: H / k, k: k };
  }
  function layout() {
    var box = svg.getBoundingClientRect(), W = Math.max(1, box.width), H = Math.max(1, box.height);
    var hb = Math.min(H * .5, el.head.offsetTop + el.head.offsetHeight + 14);
    var wide = { you: { x: -400, y: 58, s: 1.7 }, maya: { x: 400, y: 58, s: 1.7 }, safe: { x: 0, y: 52, s: 1 }, ana: { x: -40, y: -206, s: 1.15 }, bubble: { x: -396, y: -100, s: 1 }, cardY: -113, coin: 1,
      b0: { x0: -585, x1: 585, y0: -132, y1: 212 }, b2: { x0: -585, x1: 585, y0: -275, y1: 212 } };
    var comp = { you: { x: -200, y: 150, s: 1.35 }, maya: { x: 200, y: 150, s: 1.35 }, safe: { x: 0, y: 132, s: .78 }, ana: { x: -50, y: -80, s: 1 }, bubble: { x: -160, y: 0, s: .86 }, cardY: 3, coin: .88,
      b0: { x0: -325, x1: 300, y0: -28, y1: 280 }, b2: { x0: -325, x1: 300, y0: -150, y1: 280 } };
    var fw = fit(wide.b0, W, H, hb, H - 4, .5), fc = fit(comp.b0, W, H, hb, H - 4, .5);
    if (fw.k * wide.you.s >= fc.k * comp.you.s) { L = wide; L.f0 = fw; } else { L = comp; L.f0 = fc; }
    L.f2 = fit(L.b2, W, H, W < 720 ? 104 : 66, H - 4, .5);
    put($('nYou'), L.you.x, L.you.y + 54 * L.you.s + 26); put($('rYou'), L.you.x, L.you.y + 54 * L.you.s + 46);
    put($('nMaya'), L.maya.x, L.maya.y + 54 * L.maya.s + 26); put($('rMaya'), L.maya.x, L.maya.y + 54 * L.maya.s + 46);
    put(el.nAna, L.ana.x + 54 * L.ana.s + 8, L.ana.y - 4); put(el.rAna, L.ana.x + 54 * L.ana.s + 8, L.ana.y + 16);
  }

  /* ---------- characters ---------- */
  function blinkOf(t, phase) { var c = (t + phase) % 3.7; return c < .17 ? Math.sin(c / .17 * Math.PI) : 0; }
  function pose(node, o) {
    var bob = reduced ? 0 : Math.sin(o.t * 1.5 + o.phase) * 4.5;
    node.setAttribute('transform', 'translate(' + o.x + ' ' + (o.y + bob) + ') rotate(' + (o.tilt || 0) + ') scale(' + o.s + ')');
    node.setAttribute('opacity', o.o === undefined ? 1 : o.o);
    var shut = o.mood === 'sleep' ? 1 : (reduced ? 0 : blinkOf(o.t, o.phase));
    var wide = o.mood === 'excited' || o.mood === 'surprised' ? 1.14 : 1;
    var sy = (1 - .9 * shut) * wide;
    var lx = clamp(o.lx || 0, -1, 1), ly = clamp(o.ly || 0, -1, 1);
    var ey = Number(node.getAttribute('data-ey') || -8);
    node.querySelector('.eyes').setAttribute('transform', 'translate(' + (lx * 3.4) + ' ' + (ly * 2.6 - ey * (sy - 1)) + ') scale(' + wide + ' ' + sy + ')');
    var gl = node.querySelector('.gl');
    gl.setAttribute('transform', 'translate(' + (lx * 2) + ' ' + (ly * 1.6) + ')');
    gl.setAttribute('opacity', shut > .5 ? 0 : 1);
    var mouth = o.mood === 'sleep' ? 'calm' : o.mood;
    var ms = node.querySelectorAll('.m');
    for (var k = 0; k < ms.length; k++) ms[k].style.display = ms[k].classList.contains('m-' + mouth) ? '' : 'none';

  }
  function lookAt(from, tx, ty) { var dx = tx - from.x, dy = ty - from.y, d = Math.max(1, Math.sqrt(dx * dx + dy * dy)); var k = Math.min(1, d / 160); return { x: dx / d * k, y: dy / d * k }; }
  function arc(a, b, e, h) { return { x: lerp(a.x, b.x, e), y: lerp(a.y, b.y, e) - Math.sin(Math.PI * e) * h }; }
  function ring(n, x, y, e, color, size) {
    var r = rings[n];
    if (e <= 0 || e >= 1) { r.setAttribute('opacity', 0); return; }
    r.setAttribute('cx', x); r.setAttribute('cy', y); r.setAttribute('r', lerp(8, size || 44, eo(e)));
    r.setAttribute('stroke', color); r.setAttribute('opacity', 1 - e);
  }

  /* ---------- the film: p is scroll progress 0..1, t is seconds ---------- */
  var SAY = 'Hire a logo designer, max 50k sats.';
  /* the film counts in coins of 12,500 sats: 50,000 for the price, 25,000 for the deposit */
  function sats(units) { return (Math.round(units * 2) * 500).toLocaleString('en-US'); }
  var t0 = null, pointer = null;
  /* ---------- the scene card, and the colour of the progress line ---------- */
  var SCENES = [
    { step: '', title: '', keys: '', money: '', col: '#f3c357' },
    { step: 'The deal', title: 'Both lock money', keys: '', money: '75,000 sats go into the safe', col: '#f3c357' },
    { step: 'The rule', title: '2 of 3 keys open it', keys: '', money: 'Nobody opens it alone', col: '#7cc4ff' },
    { step: 'Ending 1 of 3', title: 'All good', keys: 'you,ana', money: '75,000 sats → Ana', col: '#4ade80' },
    { step: 'Ending 2 of 3', title: 'What if Ana vanishes?', keys: 'you,leo', money: '75,000 sats → You', col: '#ff9f5a' },
    { step: 'Ending 3 of 3', title: 'What if you disagree?', keys: 'leo,ana', money: '50,000 → Ana · 25,000 → You', col: '#ff6b8b' }
  ];
  var CUTS = [.045, .20, .36, .54, .76];
  var scn = $('scn'), lastScene = -2, afterFilm = false, ticks = [];
  function showScene(i) {
    if (i === lastScene) return;
    lastScene = i;
    var sc = SCENES[i < 0 ? 0 : i];
    document.documentElement.style.setProperty('--scene', sc.col);
    if (!scn || i < 1) return;
    $('scnStep').textContent = sc.step; $('scnTitle').textContent = sc.title; $('scnMoney').textContent = sc.money;
    var chips = scn.querySelectorAll('[data-k]');
    for (var k = 0; k < chips.length; k++) chips[k].classList.toggle('on', sc.keys.indexOf(chips[k].getAttribute('data-k')) >= 0);
  }
  /* small gaps on the progress line where one scene ends and the next begins */
  function layoutTicks() {
    var bar = $('pageProg') && $('pageProg').parentNode;
    if (!bar) return;
    var total = document.documentElement.scrollHeight - window.innerHeight, span = film.offsetHeight - window.innerHeight;
    var marks = CUTS.concat([1]);
    for (var k = 0; k < marks.length; k++) {
      if (!ticks[k]) { ticks[k] = document.createElement('u'); bar.appendChild(ticks[k]); }
      ticks[k].style.left = (total > 0 ? clamp((film.offsetTop + span * marks[k]) / total) * 100 : 0) + '%';
    }
  }

  function render(t, p) {
    if (t0 === null) t0 = t;
    var q1 = prog(p, .045, .20), q2 = prog(p, .20, .36), q3 = prog(p, .36, .54), q4 = prog(p, .54, .76), q5 = prog(p, .76, .975);
    var qq = q5 > 0 ? q5 : q4; /* the what-if scene in progress, if any */
    if (!afterFilm) showScene(p < CUTS[0] ? 0 : p < CUTS[1] ? 1 : p < CUTS[2] ? 2 : p < CUTS[3] ? 3 : p < CUTS[4] ? 4 : 5);
    if (scn) scn.style.opacity = prog(p, .03, .05);
    var hero = 1 - prog(p, .01, .045);
    var S = L.safe, Y = L.you, M = L.maya, A = L.ana;
    var cam = eio(prog(p, .01, .055)), f0 = L.f0, f2 = L.f2;
    svg.setAttribute('viewBox', lerp(f0.x, f2.x, cam) + ' ' + lerp(f0.y, f2.y, cam) + ' ' + lerp(f0.w, f2.w, cam) + ' ' + lerp(f0.h, f2.h, cam));
    var slotTop = { x: S.x, y: S.y - 132 * S.s };
    var slot = { you: { x: S.x - 64 * S.s, y: S.y + 100 * S.s }, ana: { x: S.x, y: S.y + 100 * S.s }, maya: { x: S.x + 64 * S.s, y: S.y + 100 * S.s } };
    var youHand = { x: Y.x + 58 * Y.s, y: Y.y - 6 }, mayaHand = { x: M.x - 58 * M.s, y: M.y - 6 };
    var n, a, b, e, pos, c;

    /* money: six coins go in during scene 1 and come out during scene 3 */
    var spec = [];
    for (n = 0; n < 4; n++) spec.push({ from: youHand, a: .05 + n * .1, col: C.you });
    for (n = 0; n < 2; n++) spec.push({ from: mayaHand, a: .48 + n * .1, col: C.maya });
    var reopen = q5 > 0 ? eio(prog(q5, .62, .72)) : eio(prog(q4, .6, .7));
    var open = qq > 0 ? Math.max(1 - eio(prog(qq, .1, .16)), reopen) : eio(prog(q3, .5, .66));
    var paying = q3 > .58;
    var amount = 0, gulp = 0;
    for (n = 0; n < 6; n++) {
      c = coins[n];
      if (!paying) {
        a = spec[n].a; b = a + .3; e = prog(q1, a, b);
        amount += prog(q1, b - .03, b) * 12.5;
        if (e > 0 && e < 1) {
          pos = arc(spec[n].from, slotTop, eio(e), 120 * S.s + 40);
          var sc = L.coin * (e > .9 ? lerp(1, .55, (e - .9) / .1) : Math.min(1, e / .08));
          c.setAttribute('transform', 'translate(' + pos.x + ' ' + pos.y + ') rotate(' + (e * 380) + ') scale(' + sc + ')');
          c.setAttribute('opacity', 1);
        } else c.setAttribute('opacity', 0);
        ring(n, slotTop.x, slotTop.y, prog(q1, b - .01, b + .1), spec[n].col, 40);
        var g = prog(q1, b - .01, b + .07);
        if (g > 0 && g < 1) gulp = Math.max(gulp, Math.sin(g * Math.PI));
      } else {
        a = .6 + n * .04; b = a + .18; e = prog(q3, a, b);
        amount += (1 - prog(q3, a, a + .03)) * 12.5;
        if (e > 0 && e < 1) {
          pos = arc({ x: S.x + 10 * S.s, y: S.y + 4 * S.s }, { x: M.x - 20, y: M.y - 10 }, eio(e), 110);
          c.setAttribute('transform', 'translate(' + pos.x + ' ' + pos.y + ') rotate(' + (e * 380) + ') scale(' + (L.coin * (e > .88 ? lerp(1, .4, (e - .88) / .12) : 1)) + ')');
          c.setAttribute('opacity', 1);
        } else c.setAttribute('opacity', 0);
        ring(n, 0, 0, 0);
      }
    }
    /* what-if scenes: a visible rewind (the coins fly back into the safe), then the safe pays You (scene 4) or splits between Ana and You (scene 5) */
    if (qq > 0) {
      amount = 0;
      var backFrom = q5 > 0 ? { x: Y.x + 20, y: Y.y - 10 } : { x: M.x - 20, y: M.y - 10 };
      for (n = 0; n < 6; n++) {
        c = coins[n];
        var ra = n * .012, rb = ra + .08, re = prog(qq, ra, rb);
        amount += prog(qq, rb - .01, rb) * 12.5;
        var toAna = q5 > 0 && n < 4, dest = toAna ? { x: M.x - 20, y: M.y - 10 } : { x: Y.x + 20, y: Y.y - 10 };
        a = .7 + n * .03; b = a + .14; e = prog(qq, a, b);
        amount -= prog(qq, a, a + .03) * 12.5;
        if (re > 0 && re < 1) {
          pos = arc(backFrom, { x: S.x, y: S.y + 4 * S.s }, eio(re), 110);
          c.setAttribute('transform', 'translate(' + pos.x + ' ' + pos.y + ') rotate(' + (-re * 380) + ') scale(' + (L.coin * (re > .88 ? lerp(1, .4, (re - .88) / .12) : 1)) + ')');
          c.setAttribute('opacity', 1);
        } else if (e > 0 && e < 1) {
          pos = arc({ x: S.x + (toAna ? 10 : -10) * S.s, y: S.y + 4 * S.s }, dest, eio(e), 110);
          c.setAttribute('transform', 'translate(' + pos.x + ' ' + pos.y + ') rotate(' + (e * 380) + ') scale(' + (L.coin * (e > .88 ? lerp(1, .4, (e - .88) / .12) : 1)) + ')');
          c.setAttribute('opacity', 1);
        } else c.setAttribute('opacity', 0);
      }
      amount = Math.max(0, amount);
      if (q5 <= 0) ring(0, M.x, M.y - 10, prog(q4, .2, .38), C.maya, 64 * M.s);
    }
    var rw = $('rew');
    rw.setAttribute('transform', 'translate(' + S.x + ' ' + (S.y - 158 * S.s) + ') scale(' + S.s + ')');
    rw.setAttribute('opacity', qq > 0 ? prog(qq, 0, .03) * (1 - prog(qq, .13, .17)) : 0);
    el.amt.textContent = sats(amount);
    el.lbl.textContent = open > .5 ? '' : (q1 >= 1 ? 'SATS · LOCKED' : 'SATS');

    /* the safe: asleep, wakes when money arrives, opens when two keys turn */
    var awake = prog(q1, .02, .1);
    el.safe.setAttribute('transform', 'translate(' + S.x + ' ' + S.y + ') scale(' + S.s + ')');
    el.safeBody.setAttribute('transform', 'translate(0 132) scale(' + (1 + .012 * gulp) + ' ' + (1 - .018 * gulp) + ') translate(0 -132)');
    var sShut = Math.max(1 - awake, reduced ? 0 : blinkOf(t, 1.3) * awake);
    var sk = (1 - .9 * sShut) * (open > .2 ? 1.2 : 1);
    el.safeEyes.setAttribute('transform', 'translate(0 ' + (-98 * (1 - sk)) + ') scale(1 ' + sk + ')');
    el.door.setAttribute('transform', 'translate(-98 0) scale(' + (1 - .9 * open) + ' 1) translate(98 0)');
    el.doorFace.setAttribute('opacity', 1 - prog(open, 0, .22));
    el.amtIn.textContent = el.amt.textContent + ' sats';
    el.amtIn.setAttribute('opacity', prog(open, .45, .85));
    el.glow.setAttribute('opacity', open * (amount > 1 ? .9 : .35));

    /* Ana arrives in scene 2 and dozes off in scene 3 */
    var anaIn = eo(prog(q2, 0, .3));
    var asleep = q3 > .72 && q4 < .38;
    var anaPos = { x: A.x, y: lerp(A.y - 300, A.y, anaIn) };
    pose(el.ana, { t: t, phase: 2.1, x: anaPos.x, y: anaPos.y, s: A.s, o: prog(q2, 0, .08), mood: asleep ? 'sleep' : 'calm', lx: q5 > .16 && q5 < .48 && !reduced ? Math.sin(t * 1.6) : .2, ly: .8, tilt: asleep ? 7 : 0 });
    var an = prog(q2, .2, .32);
    el.nAna.setAttribute('opacity', an); el.rAna.setAttribute('opacity', an);
    var zo = asleep ? prog(q3, .72, .8) : 0;
    var zt = reduced ? .5 : (t * .5) % 1, zt2 = reduced ? .2 : (t * .5 + .5) % 1;
    put(el.z1, A.x + 34 * A.s + zt * 14, A.y - 44 * A.s - zt * 22); el.z1.setAttribute('opacity', zo * (1 - zt));
    put(el.z2, A.x + 46 * A.s + zt2 * 14, A.y - 58 * A.s - zt2 * 22); el.z2.setAttribute('opacity', zo * (1 - zt2));

    /* the delivery: Maya's logo flies to You */
    var cf = prog(q3, 0, .26);
    var cardPos = arc({ x: M.x - 40, y: L.cardY + 30 }, { x: Y.x + 40, y: L.cardY + 30 }, eio(cf), 34);
    el.card.setAttribute('transform', 'translate(' + cardPos.x + ' ' + cardPos.y + ') rotate(' + lerp(8, -6, cf) + ')');
    el.card.setAttribute('opacity', q3 > 0 ? Math.min(prog(cf, 0, .12), 1 - prog(q3, .3, .4)) : 0);

    /* keys: appear, fly to their slots, then two of them turn */
    var tYou = q5 > 0 ? 1 - eio(prog(q5, 0, .08)) : q4 > 0 ? Math.max(1 - eio(prog(q4, 0, .08)), eio(prog(q4, .42, .5))) : eio(prog(q3, .28, .4));
    var tLeo = q5 > 0 ? Math.max(1 - eio(prog(q5, 0, .08)), eio(prog(q5, .46, .54))) : eio(prog(q4, .5, .58));
    var tAna = q5 > 0 ? eio(prog(q5, .54, .62)) : q4 > 0 ? 1 - eio(prog(q4, 0, .08)) : eio(prog(q3, .38, .5));
    var pulse = q5 > 0 ? [-1, .54, .62] : q4 > 0 ? [.5, .58, -1] : [.4, -1, .5];
    var ks = [
      { node: el.kYou, from: youHand, to: slot.you, a: .26, f: .44, turn: tYou, col: C.you, r: 6 },
      { node: el.kAna, from: { x: anaPos.x - 70 * A.s, y: anaPos.y + 36 * A.s }, to: slot.ana, a: .36, f: .58, turn: tLeo, col: C.ana, r: 8 },
      { node: el.kMaya, from: mayaHand, to: slot.maya, a: .31, f: .51, turn: tAna, col: C.maya, r: 7 }
    ];
    for (n = 0; n < 3; n++) {
      var k = ks[n], pop = eo(prog(q2, k.a, k.a + .12)), fly = eio(prog(q2, k.f, k.f + .24)), ins = eio(prog(q2, k.f + .24, k.f + .33));
      var below = 36 * S.s;
      var kp = fly < 1 ? arc({ x: k.from.x, y: k.from.y - 46 * pop }, { x: k.to.x, y: k.to.y + below }, fly, 50) : { x: k.to.x, y: k.to.y + below * (1 - ins) };
      k.node.setAttribute('transform', 'translate(' + kp.x + ' ' + kp.y + ') rotate(' + (lerp(-24, 0, fly) + 90 * k.turn) + ') scale(' + (pop * lerp(1.25, S.s, fly)) + ')');
      var shaft = k.node.querySelector('.shaft');
      shaft.setAttribute('transform', 'translate(0 -10) scale(1 ' + Math.max(.001, 1 - ins) + ')');
      shaft.setAttribute('opacity', ins > .98 ? 0 : 1);
      $(['litYou', 'litAna', 'litMaya'][n]).setAttribute('opacity', k.turn * .5);
      k.node.setAttribute('opacity', pop > 0 ? 1 : 0);
      ring(k.r, k.to.x, k.to.y, pulse[n] < 0 ? 0 : prog(qq > 0 ? qq : q3, pulse[n] - .01, pulse[n] + .1), k.col, 46);
    }

    /* You and Maya: where they look and how they feel */
    var yl = lookAt(Y, S.x, S.y - 40), ml = lookAt(M, S.x, S.y - 40);
    if (hero > .5 && pointer) { yl = lookAt(Y, pointer.x, pointer.y); ml = lookAt(M, pointer.x, pointer.y); }
    if (q1 > 0 && q1 < .5) yl = lookAt(Y, slotTop.x, slotTop.y - 60);
    if (q1 >= .5 && q1 < .9) ml = lookAt(M, slotTop.x, slotTop.y - 60);
    if (q2 > .05 && q2 < .4) { yl = lookAt(Y, anaPos.x, anaPos.y); ml = lookAt(M, anaPos.x, anaPos.y); }
    if (q3 > 0 && q3 < .3) { yl = lookAt(Y, cardPos.x, cardPos.y); ml = lookAt(M, cardPos.x, cardPos.y); }
    if (q3 > .62) { yl = lookAt(Y, M.x, M.y); ml = lookAt(M, S.x + 60, S.y - 60); }
    if (qq > 0 && qq < .16) { yl = lookAt(Y, S.x, S.y); ml = lookAt(M, S.x, S.y); }
    if (q4 > .18 && q4 < .42) yl = lookAt(Y, M.x, M.y);
    if (q4 >= .42 && q4 < .66) yl = lookAt(Y, anaPos.x, anaPos.y);
    if (q4 >= .66) yl = lookAt(Y, S.x, S.y);
    if (q5 > .16 && q5 < .48) { yl = lookAt(Y, M.x, M.y); ml = lookAt(M, Y.x, Y.y); }
    if (q5 >= .48) { yl = lookAt(Y, anaPos.x, anaPos.y); ml = lookAt(M, anaPos.x, anaPos.y); }
    if (q5 >= .72) { yl = lookAt(Y, S.x, S.y); ml = lookAt(M, S.x, S.y); }
    var typed = clamp((t - t0 - .7) / 1.7);
    var youMood = q3 > .24 && q3 < .5 ? 'excited' : (q1 > .45 || q2 > 0 ? 'happy' : (q1 > 0 || typed < 1 ? 'curious' : 'happy'));
    var mayaMood = q3 > .66 ? 'excited' : (q1 > .45 && q1 < .6 ? 'curious' : 'happy');
    var tiff = q5 > 0 ? (q5 < .16 ? 'curious' : q5 < .48 ? 'surprised' : q5 > .74 ? 'happy' : 'curious') : '';
    if (tiff) { youMood = tiff; mayaMood = tiff; }
    else if (q4 > 0) { youMood = q4 > .74 ? 'excited' : (q4 > .2 && q4 < .44 ? 'surprised' : 'curious'); mayaMood = 'curious'; }
    var gone = q5 > 0 ? 1 - prog(q5, 0, .1) : eio(prog(q4, .2, .34));
    pose(el.you, { t: t, phase: 0, x: Y.x, y: Y.y, s: Y.s, mood: youMood, lx: yl.x, ly: yl.y });
    pose(el.maya, { t: t, phase: 1.2, x: M.x, y: M.y - 34 * gone, s: M.s * (1 - .3 * gone), o: 1 - gone, mood: mayaMood, lx: ml.x, ly: ml.y, tilt: q3 > .7 && qq <= 0 && !reduced ? Math.sin(t * 3) * 2 : 0 });
    $('nMaya').setAttribute('opacity', 1 - gone); $('rMaya').setAttribute('opacity', 1 - gone);
    var bo = prog(q5, .16, .22) * (1 - prog(q5, .44, .5)), bj = reduced ? 0 : Math.abs(Math.sin(t * 5)) * 8;
    put($('bang1'), Y.x + 34 * Y.s, Y.y - 50 * Y.s - bj); $('bang1').setAttribute('opacity', bo);
    put($('bang2'), M.x - 34 * M.s, M.y - 50 * M.s - bj); $('bang2').setAttribute('opacity', bo);

    /* sparks when Maya is paid */
    for (n = 0; n < 16; n++) {
      var seed = (n * 7 % 16) / 16, se = q5 > 0 ? 0 : prog(q4 > 0 ? q4 : q3, (q4 > 0 ? .8 : .76) + seed * .1, .98);
      var ang = n / 16 * Math.PI * 2, rad = lerp(20, 120 + seed * 60, eo(se));
      var who = q4 > 0 ? Y : M;
      sparks[n].setAttribute('cx', who.x + Math.cos(ang) * rad); sparks[n].setAttribute('cy', who.y - 10 + Math.sin(ang) * rad * .8 - se * 30);
      sparks[n].setAttribute('r', lerp(5, 1, se)); sparks[n].setAttribute('fill', n % 3 ? C.gold : (q4 > 0 ? C.you : C.maya));
      sparks[n].setAttribute('opacity', se > 0 && se < 1 ? (1 - se) * .9 : 0);
    }

    /* the line You typed to your AI */
    el.bubble.setAttribute('transform', 'translate(' + L.bubble.x + ' ' + L.bubble.y + ') scale(' + L.bubble.s + ')');
    el.bubble.setAttribute('opacity', hero);
    var chars = Math.floor(typed * SAY.length), caret = !reduced && (typed < 1 || Math.floor(t * 2) % 2 === 0);
    el.say.textContent = SAY.slice(0, chars) + (caret ? '|' : '');

    /* words */
    el.head.style.opacity = hero; el.head.style.transform = 'translateY(' + (-(1 - hero) * 20) + 'px)';
    var win = [[-1, .045], [.05, .20], [.205, .36], [.365, .54], [.545, .76], [.765, 2]];
    for (n = 0; n < 6; n++) {
      var o = n === 0 ? hero : prog(p, win[n][0], win[n][0] + .035) * (1 - prog(p, win[n][1] - .03, win[n][1]));
      el.caps[n].style.opacity = o; el.caps[n].style.transform = 'translateY(' + ((1 - o) * 16) + 'px)';
      el.caps[n].style.pointerEvents = n === 0 && o > .5 ? 'auto' : 'none';
    }
  }

  var cheerAt = null, pointer2 = null, svg2 = $('svg2');
  /* the cast hides behind the footer ledge, very large, the two on the sides half out of the screen */
  var rise = 0, E = { s: 3, xl: -430, xr: 430 };
  function layoutEnd() {
    var r = svg2.getBoundingClientRect(), halfW = 150 * Math.max(.8, r.width / Math.max(1, r.height));
    svg2.setAttribute('viewBox', (-halfW) + ' -300 ' + (halfW * 2) + ' 300');
    var sc = Math.min(3, halfW / 112);
    E = { s: sc, xl: -halfW + 22 * sc, xr: halfW - 22 * sc };
    var xs = [E.xl - 34 * sc, E.xl + 34 * sc, -32 * sc, 32 * sc, E.xr - 34 * sc, E.xr + 34 * sc];
    for (var k = 0; k < 6; k++) {
      var hd = $('hd' + k);
      hd.setAttribute('x', xs[k] - 7.5 * sc); hd.setAttribute('y', -7 * sc); hd.setAttribute('width', 15 * sc); hd.setAttribute('height', 11 * sc); hd.setAttribute('rx', 5.5 * sc);
    }
    $('z3').style.fontSize = (9 * sc) + 'px'; $('z4').style.fontSize = (9 * sc) + 'px';
  }
  function renderEnd(t) {
    var sc = E.s, j = cheerAt === null ? 99 : t - cheerAt, cheer = j < 4.5;
    var near = pointer2 && pointer2.y > -330 && pointer2.y < 80;
    rise += ((near || cheer ? 1 : 0) - rise) * (reduced ? 1 : .09);
    var hop = cheer && !reduced ? -Math.abs(Math.sin(j * 6.5)) * 9 * sc * Math.max(0, 1 - j / 2.6) : 0;
    function peek(ph) { return reduced ? 0 : Math.pow(Math.max(0, Math.sin(t * .6 + ph)), 5) * 12 * sc; }
    var tg = pointer2 || { x: 0, y: -600 };
    var Y2 = { x: E.xl, y: 6 * sc - peek(0) * (1 - rise) - rise * 25 * sc + hop };
    var M2 = { x: E.xr, y: 4 * sc - peek(2.4) * (1 - rise) - rise * 23 * sc + hop * .85 };
    var A2 = { x: 0, y: cheer ? -24 * sc + hop * .5 : -8 * sc };
    var yl = lookAt(Y2, tg.x, tg.y), ml = lookAt(M2, tg.x, tg.y);
    var mood = cheer ? 'excited' : (rise > .5 ? 'happy' : 'curious');
    pose($('you2'), { t: t, phase: .4, x: Y2.x, y: Y2.y, s: sc, mood: mood, lx: yl.x, ly: yl.y, tilt: 4 });
    pose($('maya2'), { t: t, phase: 1.7, x: M2.x, y: M2.y, s: sc, mood: mood, lx: ml.x, ly: ml.y, tilt: -4 });
    pose($('ana2'), { t: t, phase: 2.6, x: A2.x, y: A2.y, s: sc * .92, mood: cheer ? 'surprised' : 'sleep', tilt: cheer ? 0 : 8, lx: 0, ly: -.5 });
    var zt = reduced ? .5 : (t * .5) % 1, zt2 = reduced ? .2 : (t * .5 + .5) % 1, zo = cheer ? 0 : 1;
    put($('z3'), (38 + zt * 10) * sc, (-50 - zt * 16) * sc); $('z3').setAttribute('opacity', zo * (1 - zt));
    put($('z4'), (48 + zt2 * 10) * sc, (-64 - zt2 * 16) * sc); $('z4').setAttribute('opacity', zo * (1 - zt2));
    for (var n = 0; n < 14; n++) {
      var e = $('es' + n), cx = n % 2 ? E.xr - 20 * sc : E.xl + 20 * sc, se = clamp((j - .05 - (n % 5) * .06) / 1.5);
      var ang = -Math.PI * (.12 + .76 * ((n * 5 % 14) / 13)), rad = lerp(14, 70, eo(se)) * sc;
      e.setAttribute('cx', cx + Math.cos(ang) * rad); e.setAttribute('cy', -34 * sc + Math.sin(ang) * rad + se * se * 20 * sc);
      e.setAttribute('r', lerp(2.6, .8, se) * sc); e.setAttribute('fill', n % 3 === 0 ? C.gold : (n % 2 ? C.maya : C.you));
      e.setAttribute('opacity', cheer && se > 0 && se < 1 && !reduced ? (1 - se) : 0);
    }
  }

  /* ---------- scroll + clock ---------- */
  var target = 0, smooth = 0, running = false, visible = true, visibleEnd = false;
  function readScroll() {
    var r = film.getBoundingClientRect(), span = r.height - window.innerHeight;
    target = span > 0 ? clamp(-r.top / span) : 0;
    afterFilm = r.bottom < window.innerHeight * .55;
    if (afterFilm) showScene(-1);
    var doc = document.documentElement, total = doc.scrollHeight - window.innerHeight;
    $('pageProg').style.transform = 'scaleX(' + (total > 0 ? clamp((window.pageYOffset || doc.scrollTop) / total) : 0) + ')';
  }
  function frame(now) {
    if (dead || (!visible && !visibleEnd)) { running = false; return; }
    smooth += (target - smooth) * (reduced ? 1 : .16);
    if (Math.abs(target - smooth) < .0003) smooth = target;
    if (visible) render(now / 1000, smooth);
    if (visibleEnd) renderEnd(now / 1000);
    requestAnimationFrame(frame);
  }
  function start() { if (!running) { running = true; requestAnimationFrame(frame); } }
  on(window, 'scroll', readScroll, { passive: true });
  on(window, 'resize', function () { layout(); layoutEnd(); layoutTicks(); readScroll(); });
  on(window, 'pointermove', function (ev) {
    var m = svg.getScreenCTM(); if (!m) return;
    var pt = svg.createSVGPoint(); pt.x = ev.clientX; pt.y = ev.clientY;
    var w = pt.matrixTransform(m.inverse()); pointer = { x: w.x, y: w.y };
    var m2 = svg2.getScreenCTM(); if (m2) { var w2 = pt.matrixTransform(m2.inverse()); pointer2 = { x: w2.x, y: w2.y }; }
  }, { passive: true });
  if ('IntersectionObserver' in window) {
    var io1 = new IntersectionObserver(function (es) { visible = es[0].isIntersecting; if (visible) start(); }, { threshold: 0 });
    var io2 = new IntersectionObserver(function (es) { visibleEnd = es[0].isIntersecting; if (visibleEnd) start(); }, { threshold: 0 });
    io1.observe(film); io2.observe(svg2); observers.push(io1, io2);
  }
  layout(); readScroll(); smooth = target;
  if (document.fonts && document.fonts.ready) document.fonts.ready.then(function () { if (!dead) { layout(); layoutTicks(); } });
  render(performance.now() / 1000, smooth);
  layoutEnd();
  layoutTicks();
  renderEnd(performance.now() / 1000);
  start();

  /* ---------- "Get prompt" glides down to the last section ---------- */
  var gliding = 0;
  function glideTo(y) {
    var from = window.pageYOffset, dist = y - from, t0g = null, ticket = ++gliding;
    var dur = Math.min(2400, Math.max(900, Math.abs(dist) * .55));
    function step(now) {
      if (dead || ticket !== gliding) return;
      if (t0g === null) t0g = now;
      var k = Math.min(1, (now - t0g) / dur);
      window.scrollTo(0, from + dist * eio(k));
      if (k < 1) requestAnimationFrame(step);
    }
    requestAnimationFrame(step);
  }
  var gos = document.querySelectorAll('a[href^="#"]');
  for (var gi = 0; gi < gos.length; gi++) on(gos[gi], 'click', function (ev) {
    ev.preventDefault();
    var id = this.getAttribute('href').slice(1), to = document.getElementById(id);
    if (!to) return;
    var y = id === 'film' ? 0 : to.getBoundingClientRect().top + window.pageYOffset - 56;
    if (reduced) window.scrollTo(0, y); else glideTo(y);
  });
  on(window, 'wheel', function () { gliding++; }, { passive: true });
  on(window, 'touchstart', function () { gliding++; }, { passive: true });

  return {
    /* the footer cast celebrates (called when the prompt is copied) */
    cheer: function () { cheerAt = performance.now() / 1000; },
    destroy: function () {
      dead = true; gliding++;
      off.forEach(function (f) { f(); });
      observers.forEach(function (o) { o.disconnect(); });
      ticks.forEach(function (u) { if (u.parentNode) u.parentNode.removeChild(u); });
      document.documentElement.style.removeProperty('--scene');
    }
  };
}
