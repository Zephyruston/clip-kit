/* clip-kit UI 候选共用引擎 —— 仅用于浏览器原型，不进入产品代码。
 *
 * 作用：用与 src/ui/state.rs 相同的交互语义驱动所有候选页
 *（过滤、键盘导航、Alt+1..9 快选、置顶/删除、两步清空 3s 复位、写回模拟、
 * toast、离线横幅、空状态/无匹配、图片悬停预览、Esc 关闭并重置）。
 *
 * 候选页只负责“长什么样”：
 *   - 在 HTML 里放置 data-ck 钩子（见下方 boot()）；
 *   - 定义模板函数 CK.row(item, ui)，可选 CK.preview / CK.detail /
 *     CK.group / CK.groupHeader；
 *   - 最后调用 CK.boot()。
 *
 * 示例数据全部为合成内容，不含任何真实剪贴板数据。
 */
(function () {
  'use strict';

  const MIN = 60;
  const HOUR = 3600;
  const DAY = 86400;
  const TOAST_MS = 2000;
  const CONFIRM_MS = 3000;
  const PAGE = 8;
  const PREVIEW_CHARS = 120;

  // ---------- 内联图标（16×16，随文字颜色；GPUI 中对应 svg() + AssetSource） ----------
  const ICONS = {
    search: '<circle cx="7" cy="7" r="4.25"/><path d="M10.2 10.2 14 14"/>',
    close: '<path d="M4 4l8 8M12 4l-8 8"/>',
    star: '<polygon points="8,3 9.41,6.66 13.33,6.87 10.28,9.34 11.29,13.14 8,11 4.71,13.14 5.72,9.34 2.67,6.87 6.59,6.66"/>',
    trash: '<path d="M2.5 4.5h11M6 4.5V3a.8.8 0 0 1 .8-.8h2.4a.8.8 0 0 1 .8.8v1.5M4 4.5l.6 8.6a1 1 0 0 0 1 .9h4.8a1 1 0 0 0 1-.9l.6-8.6M6.6 7.2v4M9.4 7.2v4"/>',
    image: '<rect x="2" y="3" width="12" height="10" rx="1.6"/><circle cx="5.5" cy="6.3" r="1.1"/><path d="M14 10.5 10.6 7.2 4.5 13"/>',
    text: '<path d="M2.5 4h11M2.5 7h7M2.5 10h11M2.5 13h5"/>',
    clipboard: '<rect x="3" y="3.5" width="10" height="10.5" rx="1.6"/><rect x="5.5" y="2" width="5" height="3" rx="1"/>',
    enter: '<path d="M12.5 3.5v5a2 2 0 0 1-2 2H3M5.5 8 3 10.5 5.5 13"/>',
    warning: '<path d="M8 2.2 14.6 13.4H1.4Z"/><path d="M8 6.4v3.2M8 11.5v.2"/>',
    link: '<path d="M6.8 9.2 9.2 6.8M5.3 7.4 3.9 8.8a2.2 2.2 0 0 0 3.1 3.1l1.4-1.4M10.7 8.6l1.4-1.4a2.2 2.2 0 0 0-3.1-3.1L7.6 5.5"/>',
    code: '<path d="M5.5 4.5 2 8l3.5 3.5M10.5 4.5 14 8l-3.5 3.5M9.2 3.2l-2.4 9.6"/>',
    terminal: '<path d="M2.5 4.5 6 8l-3.5 3.5M8 11.5h5.5"/>',
    mail: '<rect x="1.8" y="3.2" width="12.4" height="9.6" rx="1.6"/><path d="m2.5 4.5 5.5 4.2 5.5-4.2"/>',
  };

  function icon(name, cls, filled) {
    return (
      `<svg class="ic${cls ? ' ' + cls : ''}" viewBox="0 0 16 16" fill="${filled ? 'currentColor' : 'none'}" ` +
      `stroke="currentColor" stroke-width="${filled ? '0' : '1.5'}" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">` +
      `${ICONS[name] || ''}</svg>`
    );
  }

  // ---------- 文本工具 ----------
  function esc(s) {
    return String(s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
  }

  function escapeRegExp(s) {
    return s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  }

  function utf8len(s) {
    return new TextEncoder().encode(s).length;
  }

  function formatBytes(n) {
    if (n < 1024) return `${n} B`;
    if (n < 1048576) return `${(n / 1024).toFixed(1)} KB`;
    return `${(n / 1048576).toFixed(1)} MB`;
  }

  // 与 src/ui/state.rs::relative_time 一致的分桶。
  function relativeTime(age) {
    if (age < MIN) return '刚刚';
    if (age < HOUR) return `${Math.floor(age / 60)} 分钟前`;
    if (age < DAY) return `${Math.floor(age / HOUR)} 小时前`;
    if (age < 2 * DAY) return '昨天';
    return `${Math.floor(age / DAY)} 天前`;
  }

  function compactTime(age) {
    if (age < MIN) return 'now';
    if (age < HOUR) return `${Math.floor(age / 60)}m`;
    if (age < DAY) return `${Math.floor(age / HOUR)}h`;
    if (age < 7 * DAY) return `${Math.floor(age / DAY)}d`;
    return `${Math.floor(age / (7 * DAY))}w`;
  }

  // 与 state.rs::text_preview 等价：折叠空白、单行、最多 120 字符。
  function textPreview(text) {
    let out = '';
    let space = false;
    let truncated = false;
    for (const ch of text) {
      if (Array.from(out).length >= PREVIEW_CHARS) {
        truncated = true;
        break;
      }
      if (/\s/.test(ch)) {
        if (!space && out) {
          out += ' ';
          space = true;
        }
      } else {
        out += ch;
        space = false;
      }
    }
    return out.trimEnd() + (truncated ? '…' : '');
  }

  // 保留换行的两行预览用文本（候选 C / D）。
  function textPreview2(text, max) {
    const chars = Array.from(text.replace(/\t/g, '    '));
    const cut = chars.slice(0, max).join('').trimEnd();
    return chars.length > max ? cut + '…' : cut;
  }

  function lineCount(text) {
    const lines = text.split(/\r\n|\r|\n/);
    while (lines.length > 1 && lines[lines.length - 1] === '') lines.pop();
    return Math.max(1, lines.length);
  }

  // 轻量内容类型推断（纯函数，移植时按 item id 缓存，同 row_meta）。
  const CMD_RE = /^(?:git|cargo|make|npm|pnpm|rg|fd|jq|cd|ls|docker|python\d?|pip\d?|node|dnf|brew|apt|cp|mv|mkdir|echo|curl|wget|ssh)\b/;
  const TYPE_ICON = { url: 'link', mail: 'mail', cmd: 'terminal', code: 'code', text: 'text', image: 'image' };
  const TYPE_LABEL = { url: '链接', mail: '邮箱', cmd: '命令', code: '代码', text: '文本', image: '图片' };

  function classify(text) {
    if (/^https?:\/\//i.test(text)) return 'url';
    if (/^[\w.+-]+@[\w-]+(?:\.[\w-]+)+$/.test(text)) return 'mail';
    if (/^#!\//.test(text) || CMD_RE.test(text)) return 'cmd';
    if (/\n/.test(text) && /(?:=>|;\s*$|^\s*(?:fn|let|const|#)|\w+:\s*\S)/m.test(text)) return 'code';
    if (/^(?:let|const|fn|func|def|class|import|export)\b|[{}();=>]$/.test(text)) return 'code';
    return 'text';
  }

  // ---------- 合成示例图片（内联 SVG data URI，离线可用） ----------
  function svgUri(w, h, body) {
    return 'data:image/svg+xml;utf8,' + encodeURIComponent(
      `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}" viewBox="0 0 ${w} ${h}">${body}</svg>`
    );
  }

  const fx = (n) => Math.round(n);

  function landscape(w, h, c) {
    return svgUri(w, h,
      `<defs><linearGradient id="s" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="${c[0]}"/><stop offset="1" stop-color="${c[1]}"/></linearGradient></defs>` +
      `<rect width="${w}" height="${h}" fill="url(#s)"/>` +
      `<circle cx="${fx(w * 0.72)}" cy="${fx(h * 0.32)}" r="${fx(Math.min(w, h) * 0.085)}" fill="${c[2]}"/>` +
      `<polygon points="0,${h} ${fx(w * 0.2)},${fx(h * 0.42)} ${fx(w * 0.5)},${h}" fill="${c[3]}"/>` +
      `<polygon points="${fx(w * 0.28)},${h} ${fx(w * 0.64)},${fx(h * 0.52)} ${w},${h}" fill="${c[4]}"/>`
    );
  }

  function seaside(w, h) {
    const sea = fx(h * 0.62);
    return svgUri(w, h,
      `<defs><linearGradient id="s" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#2b1055"/><stop offset=".6" stop-color="#7597de"/><stop offset="1" stop-color="#f6c177"/></linearGradient></defs>` +
      `<rect width="${w}" height="${sea}" fill="url(#s)"/>` +
      `<circle cx="${fx(w * 0.5)}" cy="${fx(sea - h * 0.05)}" r="${fx(Math.min(w, h) * 0.11)}" fill="#ffd27d"/>` +
      `<rect y="${sea}" width="${w}" height="${h - sea}" fill="#1b2a4a"/>` +
      `<rect x="${fx(w * 0.42)}" y="${sea}" width="${fx(w * 0.16)}" height="${fx(h * 0.03)}" fill="#ffd27d" opacity=".45"/>` +
      `<rect x="${fx(w * 0.44)}" y="${fx(sea + h * 0.05)}" width="${fx(w * 0.12)}" height="${fx(h * 0.02)}" fill="#ffd27d" opacity=".28"/>`
    );
  }

  // 模拟“应用窗口截图”。
  function appShot(w, h) {
    const hh = fx(h * 0.075);
    const sx = fx(w * 0.25);
    let rows = '';
    for (let i = 0; i < 6; i++) {
      const y = fx(hh + h * 0.05 + i * h * 0.135);
      const rh = fx(h * 0.11);
      const sel = i === 1;
      rows += `<rect x="${fx(w * 0.03)}" y="${y}" width="${fx(w * 0.94)}" height="${rh}" rx="${fx(h * 0.02)}" fill="${sel ? '#3584e4' : '#ffffff'}" opacity="${sel ? 1 : 0.07}"/>` +
        `<rect x="${fx(w * 0.055)}" y="${fx(y + rh * 0.3)}" width="${fx(w * (sel ? 0.3 : 0.4))}" height="${fx(h * 0.022)}" rx="${fx(h * 0.011)}" fill="#fff" opacity="${sel ? 1 : 0.4}"/>`;
    }
    let side = '';
    for (let i = 0; i < 5; i++) {
      side += `<rect x="${fx(w * 0.03)}" y="${fx(hh + h * 0.06 + i * h * 0.14)}" width="${fx(w * 0.19)}" height="${fx(h * 0.035)}" rx="${fx(h * 0.017)}" fill="#fff" opacity="${i ? 0.22 : 0.6}"/>`;
    }
    const dots = [0, 1, 2].map((i) => `<circle cx="${fx(w - hh * (0.9 + i * 1.1))}" cy="${fx(hh / 2)}" r="${fx(hh * 0.16)}" fill="#fff" opacity=".35"/>`).join('');
    return svgUri(w, h,
      `<rect width="${w}" height="${h}" fill="#242428"/><rect width="${w}" height="${hh}" fill="#303036"/>${dots}` +
      `<rect y="${hh}" width="${sx}" height="${h - hh}" fill="#1b1b1f"/>${side}` +
      `<rect x="${sx}" y="${hh}" width="${w - sx}" height="${h - hh}" fill="#242428"/>${rows}`
    );
  }

  function shapes(w, h) {
    return svgUri(w, h,
      `<rect width="${w}" height="${h}" fill="#1b1b22"/>` +
      `<circle cx="${fx(w * 0.42)}" cy="${fx(h * 0.44)}" r="${fx(w * 0.34)}" fill="#7c6cf4" opacity=".9"/>` +
      `<circle cx="${fx(w * 0.62)}" cy="${fx(h * 0.6)}" r="${fx(w * 0.27)}" fill="#2dd4bf" opacity=".8"/>` +
      `<rect x="${fx(w * 0.14)}" y="${fx(h * 0.66)}" width="${fx(w * 0.5)}" height="${fx(h * 0.12)}" rx="${fx(w * 0.06)}" fill="#ffb454" opacity=".9" transform="rotate(-18 ${fx(w * 0.4)} ${fx(h * 0.72)})"/>`
    );
  }

  function phone(w, h) {
    let cards = '';
    for (let i = 0; i < 4; i++) {
      cards += `<rect x="${fx(w * 0.08)}" y="${fx(h * (0.24 + i * 0.15))}" width="${fx(w * 0.84)}" height="${fx(h * 0.12)}" rx="${fx(w * 0.05)}" fill="#fff" opacity="${i === 1 ? 0.2 : 0.09}"/>` +
        `<rect x="${fx(w * 0.13)}" y="${fx(h * (0.275 + i * 0.15))}" width="${fx(w * 0.4)}" height="${fx(h * 0.022)}" rx="${fx(h * 0.011)}" fill="#fff" opacity=".7"/>`;
    }
    return svgUri(w, h,
      `<defs><linearGradient id="p" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#22304a"/><stop offset="1" stop-color="#141821"/></linearGradient></defs>` +
      `<rect width="${w}" height="${h}" fill="url(#p)"/>` +
      `<rect x="${fx(w * 0.08)}" y="${fx(h * 0.07)}" width="${fx(w * 0.5)}" height="${fx(h * 0.045)}" rx="${fx(h * 0.02)}" fill="#fff" opacity=".8"/>` +
      `<rect x="${fx(w * 0.08)}" y="${fx(h * 0.14)}" width="${fx(w * 0.84)}" height="${fx(h * 0.06)}" rx="${fx(h * 0.03)}" fill="#fff" opacity=".08"/>${cards}` +
      `<rect x="${fx(w * 0.3)}" y="${fx(h * 0.95)}" width="${fx(w * 0.4)}" height="${fx(h * 0.008)}" rx="${fx(h * 0.004)}" fill="#fff" opacity=".5"/>`
    );
  }

  function chart(w, h) {
    const hs = [0.32, 0.5, 0.42, 0.68, 0.58, 0.8, 0.72, 0.9];
    const base = h * 0.86;
    const bars = hs.map((v, i) =>
      `<rect x="${fx(w * 0.12 + i * w * 0.105)}" y="${fx(base - h * v * 0.7)}" width="${fx(w * 0.06)}" height="${fx(h * v * 0.7)}" rx="${fx(w * 0.012)}" fill="#3584e4" opacity="${0.45 + v * 0.55}"/>`
    ).join('');
    const grid = [0.25, 0.5, 0.75].map((g) => `<path d="M${fx(w * 0.1)} ${fx(h * g)}H${fx(w * 0.95)}" stroke="#fff" stroke-opacity=".07"/>`).join('');
    return svgUri(w, h, `<rect width="${w}" height="${h}" fill="#1d1e24"/>${grid}${bars}<path d="M${fx(w * 0.1)} ${fx(base)}H${fx(w * 0.95)}" stroke="#fff" stroke-opacity=".25"/>`);
  }

  function palette(w, h) {
    const colors = [['#3584e4', 'blue'], ['#2dd4bf', 'teal'], ['#f6d32d', 'yellow'], ['#e01b24', 'red'],
      ['#7c6cf6', 'violet'], ['#ff7a9c', 'pink'], ['#9ece6a', 'green'], ['#2a2a30', 'surface']];
    const sw = w * 0.2;
    const sh = h * 0.3;
    const cells = colors.map(([c, n], i) => {
      const x = fx(w * 0.066 + (i % 4) * (sw + w * 0.01));
      const y = fx(h * 0.1 + Math.floor(i / 4) * (sh + h * 0.12));
      return `<rect x="${x}" y="${y}" width="${fx(sw)}" height="${fx(sh)}" rx="${fx(w * 0.012)}" fill="${c}"/>` +
        `<text x="${x}" y="${fx(y + sh + h * 0.05)}" font-family="sans-serif" font-size="${fx(h * 0.036)}" fill="#cfd6e4">${c}</text>` +
        `<text x="${x}" y="${fx(y + sh + h * 0.095)}" font-family="sans-serif" font-size="${fx(h * 0.03)}" fill="#7d8797">${n}</text>`;
    }).join('');
    return svgUri(w, h, `<rect width="${w}" height="${h}" fill="#14151a"/>${cells}`);
  }

  const IMAGES = {
    shot: { w: 1920, h: 1080, format: 'PNG', bytes: 2.4 * 1048576, src: appShot(1920, 1080) },
    mountain: { w: 800, h: 600, format: 'PNG', bytes: 312 * 1024, src: landscape(800, 600, ['#8ecae6', '#e0fbfc', '#ffd166', '#5e81ac', '#2f4858']) },
    sunset: { w: 1024, h: 768, format: 'JPEG', bytes: 418 * 1024, src: seaside(1024, 768) },
    shapes: { w: 640, h: 640, format: 'PNG', bytes: 96 * 1024, src: shapes(640, 640) },
    phone: { w: 1080, h: 1920, format: 'PNG', bytes: 1.1 * 1048576, src: phone(1080, 1920) },
    chart: { w: 1280, h: 720, format: 'JPEG', bytes: 205 * 1024, src: chart(1280, 720) },
    palette: { w: 1200, h: 800, format: 'PNG', bytes: 864 * 1024, src: palette(1200, 800) },
  };

  // [kind, 距今秒数, 文本 | 图片键, 是否置顶]
  const SPECS = [
    ['text', 12 * DAY, 'GNOME Wayland 下剪贴板读写只走 Shell 扩展，不调用 wl-copy / wl-paste。', true],
    ['text', 6 * DAY, ['#!/usr/bin/env bash', 'set -euo pipefail', 'cargo fmt --check', 'cargo clippy --all-targets -- -D warnings', 'cargo test --locked'].join('\n')],
    ['image', 3.1 * DAY, 'chart'],
    ['text', 30 * HOUR, 'make verify && make security'],
    ['text', 28 * HOUR, 'git stash push -m "wip: ui candidates"'],
    ['image', 26 * HOUR, 'phone'],
    ['text', 9 * HOUR, '生日快乐！🎉 周六聚餐别忘了。'],
    ['text', 7 * HOUR, '3f2b9c1e-8a4d-4e6f-9b0a-1c2d3e4f5a6b'],
    ['text', 5 * HOUR, 'let items = list.filter(it => it.kind === "text");'],
    ['text', 3.6 * HOUR, '剪贴板历史只保存在本地的数据目录里：目录权限 0700、文件 0600；日志与错误信息不记录任何剪贴板原文，写回与自写回抑制全部经由 GNOME Shell 扩展完成。'],
    ['image', 2.5 * HOUR, 'shapes'],
    ['text', 110 * MIN, ['---', 'title: 剪贴板 UI 候选', 'tags: [gpui, gnome, wayland]', '---'].join('\n')],
    ['text', 85 * MIN, '#3584e4'],
    ['image', 56 * MIN, 'sunset'],
    ['text', 48 * MIN, 'hello@example.com'],
    ['text', 35 * MIN, '会议改到周四下午 3 点，会议室 B，记得带投影转接头。'],
    ['text', 27 * MIN, 'git commit -m "feat: add clipboard history panel"'],
    ['image', 22 * MIN, 'mountain'],
    ['text', 14 * MIN, 'The quick brown fox jumps over the lazy dog.'],
    ['text', 9 * MIN, 'https://docs.gnome.org/hig/overview/design-principles.html'],
    ['text', 5 * MIN, ['fn relative_time(delta_ms: i64) -> String {', '    match delta_ms / 1000 {', '        s if s < 60 => "刚刚".to_owned(),', '        s if s < 3600 => format!("{} 分钟前", s / 60),', '        _ => "更早".to_owned(),', '    }', '}'].join('\n')],
    ['text', 3 * MIN, '谢谢你，晚点我把文档发给你。'],
    ['image', 75, 'shot'],
    ['text', 20, 'cargo build --release && ./target/release/clip-kit toggle'],
    ['image', 12 * DAY, 'palette', true],
  ];

  function buildItems() {
    return SPECS.map((s) => {
      if (s[0] === 'text') return { kind: 'text', age: Math.round(s[1]), text: s[2], pinned: !!s[3] };
      const img = IMAGES[s[2]];
      return { kind: 'image', age: Math.round(s[1]), img, pinned: !!s[3] };
    })
      .sort((a, b) => a.age - b.age)
      .map((raw, i) => {
        const it = { id: i + 1, kind: raw.kind, age: raw.age, text: raw.kind === 'text' ? raw.text : '', pinned: raw.pinned };
        if (raw.kind === 'image') {
          Object.assign(it, { w: raw.img.w, h: raw.img.h, format: raw.img.format, bytes: raw.img.bytes, src: raw.img.src });
          it.type = 'image';
        } else {
          Object.assign(it, {
            bytes: utf8len(raw.text),
            lines: lineCount(raw.text),
            p1: textPreview(raw.text),
            p2: textPreview2(raw.text, 200),
          });
          it.type = classify(raw.text);
        }
        it.icon = TYPE_ICON[it.type];
        it.sizeLabel = formatBytes(it.bytes);
        it.time = relativeTime(it.age);
        it.ctime = compactTime(it.age);
        return it;
      })
      // 与 Store 的 ORDER BY pinned DESC, created_at_ms DESC 一致：置顶在前，其余最新在前。
      .sort(sortItems);
  }

  const sortItems = (a, b) => (b.pinned - a.pinned) || (a.age - b.age);

  // ---------- 状态与渲染 ----------
  const S = {
    items: [], filtered: [], query: '', kind: 'all', selected: 0,
    confirmUntil: 0, confirmTimer: 0, toast: null, toastTimer: 0,
    write: false, writeTimer: 0, extOnline: true, previewId: null, closed: false, emptyMode: false,
  };
  const el = {};
  let root = null;

  const $ = (sel) => root.querySelector(sel);
  const $$ = (sel) => Array.from(root.querySelectorAll(sel));

  function computeFiltered() {
    const q = S.query.trim().toLowerCase();
    S.filtered = S.items.filter((it) => {
      if (S.kind !== 'all' && it.kind !== S.kind) return false;
      if (!q) return true;
      if (it.kind === 'image') return `${it.w}×${it.h}`.includes(q);
      return it.text.toLowerCase().includes(q);
    });
    if (S.selected >= S.filtered.length) S.selected = Math.max(0, S.filtered.length - 1);
  }

  const selectedId = () => (S.filtered[S.selected] ? S.filtered[S.selected].id : null);
  const itemById = (id) => S.items.find((it) => it.id === id);

  function renderList() {
    let html = '';
    let lastGroup = undefined;
    S.filtered.forEach((it, i) => {
      const g = CK.group ? CK.group(it) : null;
      if (g !== lastGroup) {
        if (g && CK.groupHeader) html += CK.groupHeader(g);
        lastGroup = g;
      }
      html += CK.row(it, { selected: i === S.selected, index: i, quick: i < 9 ? i + 1 : null, query: S.query.trim() });
    });
    el.list.innerHTML = html;
    syncSelection(false);
  }

  function syncSelection(scroll) {
    const id = selectedId();
    $$('[data-ck-row]').forEach((n) => n.classList.toggle('selected', Number(n.dataset.ckRow) === id));
    if (scroll && id !== null) {
      const n = el.list.querySelector(`[data-ck-row="${id}"]`);
      if (n) n.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    }
    if (el.detail) el.detail.innerHTML = id === null || !CK.detail ? '' : CK.detail(itemById(id));
  }

  function renderStatus() {
    root.dataset.toast = S.toast ? S.toast.kind : 'none';
    const plain = S.write
      ? '正在写回…'
      : !S.query.trim() && S.kind === 'all'
        ? `${S.items.length} 项`
        : `匹配 ${S.filtered.length} / ${S.items.length} 项`;
    if (el.toast) {
      el.toast.textContent = S.toast ? S.toast.text : '';
      el.toast.dataset.kind = S.toast ? S.toast.kind : '';
    }
    if (el.status) {
      el.status.textContent = S.toast && !el.toast ? S.toast.text : plain;
      el.status.dataset.kind = S.toast && !el.toast ? S.toast.kind : S.write ? 'info' : '';
    }
  }

  function syncClear() {
    const armed = S.confirmUntil > Date.now();
    root.dataset.confirm = armed ? '1' : '0';
    if (el.clearLabel) el.clearLabel.textContent = armed ? '确认清空' : '清空';
    const bar = $('[data-ck="clear-progress"]');
    if (!bar) return;
    bar.style.transition = 'none';
    bar.style.transform = 'scaleX(1)';
    if (armed) {
      void bar.offsetWidth;
      bar.style.transition = `transform ${CONFIRM_MS}ms linear`;
      bar.style.transform = 'scaleX(0)';
    }
  }

  function syncFlags() {
    const empty = S.items.length === 0;
    root.dataset.ext = S.extOnline ? 'online' : 'offline';
    root.dataset.empty = empty ? '1' : '0';
    root.dataset.nomatch = !empty && S.filtered.length === 0 ? '1' : '0';
    root.dataset.query = S.query ? '1' : '0';
    const count = (name, n) => $$(`[data-ck="${name}"]`).forEach((node) => (node.textContent = n));
    count('count', S.filtered.length);
    count('count-all', S.items.length);
    count('count-text', S.items.filter((it) => it.kind === 'text').length);
    count('count-image', S.items.filter((it) => it.kind === 'image').length);
    $$('[data-ck="filter"]').forEach((n) => n.classList.toggle('active', n.dataset.kind === S.kind));
  }

  function renderAll() {
    computeFiltered();
    syncFlags();
    syncClear();
    renderList();
    renderStatus();
  }

  function setPreview(id) {
    if (id === S.previewId) return;
    S.previewId = id;
    const it = id === null ? null : itemById(id);
    if (!it || it.kind !== 'image' || !CK.preview || !el.preview) {
      root.dataset.preview = 'off';
      return;
    }
    el.preview.innerHTML = CK.preview(it);
    // 预览放在被悬停行的另一侧，避免盖住悬停行自身的操作按钮。
    const rowEl = el.list.querySelector(`[data-ck-row="${id}"]`);
    if (rowEl) {
      const list = el.list.getBoundingClientRect();
      const row = rowEl.getBoundingClientRect();
      root.dataset.previewPos = row.top + row.height / 2 - list.top < list.height / 2 ? 'bottom' : 'top';
    }
    root.dataset.preview = 'on';
  }

  // ---------- 动作（语义对齐 src/ui/state.rs） ----------
  function toast(kind, text) {
    clearTimeout(S.toastTimer);
    S.toast = { kind, text };
    S.toastTimer = setTimeout(() => {
      S.toast = null;
      renderStatus();
    }, TOAST_MS);
    renderStatus();
  }

  function selectIndex(i, scroll) {
    S.selected = Math.max(0, Math.min(S.filtered.length - 1, i));
    syncSelection(scroll);
  }

  function move(delta) {
    if (S.filtered.length) selectIndex(S.selected + delta, true);
  }

  function togglePin(id) {
    const it = itemById(id);
    if (!it) return;
    it.pinned = !it.pinned;
    S.items.sort(sortItems);
    computeFiltered();
    S.selected = Math.max(0, S.filtered.indexOf(it));
    renderList();
    renderStatus();
    toast('success', it.pinned ? '已置顶' : '已取消置顶');
  }

  function deleteItem(id) {
    const idx = S.filtered.findIndex((it) => it.id === id);
    if (idx < 0) return;
    const keep = S.filtered[S.selected];
    const wasSelected = keep && keep.id === id;
    S.items = S.items.filter((it) => it.id !== id);
    computeFiltered();
    S.selected = wasSelected
      ? Math.max(0, Math.min(idx, S.filtered.length - 1))
      : Math.max(0, S.filtered.indexOf(keep));
    renderList();
    renderStatus();
    toast('success', '已删除');
  }

  function clearClick() {
    const now = Date.now();
    if (S.confirmUntil > now) {
      clearTimeout(S.confirmTimer);
      S.confirmUntil = 0;
      S.items = S.items.filter((it) => it.pinned);
      computeFiltered();
      S.selected = 0;
      renderAll();
      toast('success', '已清空未置顶项');
      return;
    }
    S.confirmUntil = now + CONFIRM_MS;
    S.confirmTimer = setTimeout(() => {
      S.confirmUntil = 0;
      syncClear();
    }, CONFIRM_MS);
    syncClear();
  }

  function writeBack(id) {
    if (S.closed || S.write || id === null || id === undefined) return;
    if (!S.extOnline) {
      toast('error', '写回失败：扩展未连接');
      return;
    }
    S.write = true;
    renderStatus();
    // 真实实现：扩展确认后 160ms 关闭；这里稍作停顿以便看到“✓ 已复制”。
    S.writeTimer = setTimeout(() => {
      S.write = false;
      toast('success', '✓ 已复制');
      S.writeTimer = setTimeout(closePanel, 200);
    }, 180);
  }

  function closePanel() {
    if (S.closed) return;
    clearTimeout(S.writeTimer);
    S.closed = true;
    root.classList.add('is-closed');
    document.body.classList.add('ck-closed');
  }

  function reopen() {
    S.closed = false;
    root.classList.remove('is-closed');
    document.body.classList.remove('ck-closed');
    Object.assign(S, { query: '', kind: 'all', selected: 0, toast: null, write: false, confirmUntil: 0, previewId: null });
    el.search.value = '';
    renderAll();
    el.search.focus();
  }

  function setData() {
    S.items = S.emptyMode ? [] : buildItems();
    S.selected = 0;
    renderAll();
  }

  // ---------- 事件 ----------
  function bindEvents() {
    el.search.addEventListener('input', () => {
      S.query = el.search.value;
      S.selected = 0;
      computeFiltered();
      syncFlags();
      renderList();
      renderStatus();
    });

    root.addEventListener('click', (e) => {
      const act = e.target.closest('[data-act]');
      const ck = e.target.closest('[data-ck]');
      if (act) {
        const id = Number(act.dataset.id);
        if (act.dataset.act === 'row') {
          if (S.closed) return;
          const i = S.filtered.findIndex((it) => it.id === Number(act.dataset.ckRow));
          if (i >= 0) selectIndex(i, false);
          if (CK.clickBehavior !== 'select') writeBack(Number(act.dataset.ckRow));
        } else if (act.dataset.act === 'pin') togglePin(id);
        else if (act.dataset.act === 'delete') deleteItem(id);
        else if (act.dataset.act === 'paste') writeBack(id);
      } else if (ck) {
        if (ck.dataset.ck === 'filter') {
          S.kind = ck.dataset.kind;
          S.selected = 0;
          computeFiltered();
          syncFlags();
          renderList();
          renderStatus();
        } else if (ck.dataset.ck === 'clear') clearClick();
        else if (ck.dataset.ck === 'close') closePanel();
        else if (ck.dataset.ck === 'search-clear') {
          S.query = '';
          el.search.value = '';
          S.selected = 0;
          computeFiltered();
          syncFlags();
          renderList();
          renderStatus();
          el.search.focus();
        }
      }
      if (!S.closed && document.activeElement !== el.search) el.search.focus();
    });

    el.list.addEventListener('mouseover', (e) => {
      const n = e.target.closest('[data-ck-row]');
      setPreview(n ? Number(n.dataset.ckRow) : null);
    });
    el.list.addEventListener('mouseleave', () => setPreview(null));

    document.addEventListener('keydown', (e) => {
      if (e.target instanceof Element && e.target.closest('.ck-demo')) return;
      if (S.closed) {
        if (e.key === 'Enter' || e.key === ' ' || e.key === 'v') {
          e.preventDefault();
          reopen();
        }
        return;
      }
      if (e.isComposing) return;
      const n = S.filtered.length;
      const plain = !e.ctrlKey && !e.altKey && !e.metaKey;
      if (e.key === 'Escape') {
        e.preventDefault();
        closePanel();
      } else if (plain && e.key === 'ArrowUp') {
        e.preventDefault();
        move(-1);
      } else if (plain && e.key === 'ArrowDown') {
        e.preventDefault();
        move(1);
      } else if (plain && e.key === 'PageUp') {
        e.preventDefault();
        move(-PAGE);
      } else if (plain && e.key === 'PageDown') {
        e.preventDefault();
        move(PAGE);
      } else if (plain && e.key === 'Home' && !S.query) {
        e.preventDefault();
        selectIndex(0, true);
      } else if (plain && e.key === 'End' && !S.query) {
        e.preventDefault();
        selectIndex(n - 1, true);
      } else if (plain && e.key === 'Enter') {
        e.preventDefault();
        writeBack(selectedId());
      } else if (plain && e.key === 'Delete') {
        e.preventDefault();
        if (selectedId() !== null) deleteItem(selectedId());
      } else if (e.ctrlKey && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 'p') {
        e.preventDefault();
        if (selectedId() !== null) togglePin(selectedId());
      } else if (e.altKey && !e.ctrlKey && !e.metaKey && /^[1-9]$/.test(e.key)) {
        e.preventDefault();
        const i = Number(e.key) - 1;
        if (i < n) {
          selectIndex(i, true);
          writeBack(S.filtered[i].id);
        }
      }
    });
  }

  // ---------- 舞台：演示控制条与“已关闭”遮罩（不属于面板 UI） ----------
  function injectStage() {
    const bar = document.createElement('div');
    bar.className = 'ck-demo';
    bar.innerHTML = `<span class="title">${esc(root.dataset.title || '原型')} · 演示控制（不属于面板 UI）</span>` +
      '<button data-demo="ext"></button><button data-demo="data"></button><button data-demo="reset">重置</button>';
    document.body.appendChild(bar);
    const extBtn = bar.querySelector('[data-demo="ext"]');
    const dataBtn = bar.querySelector('[data-demo="data"]');
    const sync = () => {
      extBtn.textContent = S.extOnline ? '扩展：在线' : '扩展：离线';
      extBtn.dataset.on = S.extOnline ? 'false' : 'true';
      dataBtn.textContent = S.emptyMode ? '数据：空历史' : '数据：正常';
      dataBtn.dataset.on = S.emptyMode ? 'true' : 'false';
    };
    bar.addEventListener('click', (e) => {
      const b = e.target.closest('[data-demo]');
      if (!b) return;
      if (b.dataset.demo === 'ext') S.extOnline = !S.extOnline;
      else if (b.dataset.demo === 'data') S.emptyMode = !S.emptyMode;
      else S.emptyMode = false;
      clearTimeout(S.toastTimer);
      S.toast = null;
      if (S.closed) reopen();
      else setData();
      sync();
      el.search.focus();
    });
    sync();

    const reopenEl = document.createElement('div');
    reopenEl.className = 'ck-reopen';
    reopenEl.innerHTML = '<div class="hint"><b>面板已关闭</b>点击任意处或按 <kbd>Enter</kbd> 重新打开<small>模拟 Super+Shift+V 唤起；重新打开会清空搜索并回到第一项</small></div>';
    reopenEl.addEventListener('click', reopen);
    document.body.appendChild(reopenEl);
  }

  // ---------- 对外接口 ----------
  const CK = (window.CK = {
    // 候选页覆盖：行 / 预览 / 详情 / 分组模板
    row: null,
    preview: null,
    detail: null,
    group: null,
    groupHeader: null,
    // 'activate'（默认，与现状一致：点击行即写回）| 'select'（点击仅选中，Enter/按钮写回）
    clickBehavior: 'activate',

    icon,
    esc,
    hl(text, query) {
      const safe = esc(text);
      const q = esc((query || '').trim());
      return q ? safe.replace(new RegExp(`(${escapeRegExp(q)})`, 'gi'), '<mark>$1</mark>') : safe;
    },
    // 文本条目副标题：带类型 / 不带类型
    textMeta(it, withType) {
      const parts = [];
      if (withType) parts.push(TYPE_LABEL[it.type]);
      parts.push(it.lines > 1 ? `${it.lines} 行` : it.sizeLabel, it.time);
      return parts.join(' · ');
    },
    imageMeta(it) {
      return `${it.format} · ${it.sizeLabel} · ${it.time}`;
    },
    typeLabel: (it) => TYPE_LABEL[it.type],

    boot() {
      if (root) return;
      root = document.querySelector('[data-ck-root]');
      if (!root) throw new Error('缺少 [data-ck-root]');
      el.search = $('[data-ck="search"]');
      el.list = $('[data-ck="list"]');
      el.status = $('[data-ck="status"]');
      el.toast = $('[data-ck="toast"]');
      el.preview = $('[data-ck="preview"]');
      el.detail = $('[data-ck="detail"]');
      el.clearLabel = $('[data-ck="clear-label"]');
      $$('[data-icon]').forEach((n) => (n.innerHTML = icon(n.dataset.icon, '', n.dataset.fill === '1')));
      bindEvents();
      const embed = new URLSearchParams(location.search).has('embed');
      if (!embed) injectStage();
      else document.body.classList.add('ck-embed');
      S.items = buildItems();
      renderAll();
      el.search.focus();
    },
  });
})();
