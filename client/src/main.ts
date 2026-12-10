import './style.css'
import BRAND from '@brand/brand'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { open as pickFolder } from '@tauri-apps/plugin-dialog'

// ---------------------------------------------------------------- types
type Build = { id: string; version: string; notes: string; created: number; size: number; manifest: string }
type Req = { gpus: string[]; min_vram_mb: number; min_ram_mb: number; message: string }
type Game = {
  slug: string; title: string; tagline: string; description: string; exe: string; args: string; cover?: string; hero?: string; logo?: string; build: Build; runner?: Build | null
  launch_from?: string; launch_options?: LaunchOpt[]; requirements?: Req
  developer?: string; publisher?: string; released?: string; genres?: string[]; screenshots?: string[]; trailer?: string | null
}
type LaunchOpt = { label: string; exe: string; args: string; from: string }
type Rec = { dir: string; title: string; build?: string; version?: string; size: number; exe: string; installed_at: number; pending?: string; verified_at: number; verify_repaired: number; runner_build?: string | null; runner_version?: string | null; runner_size?: number; launch_options?: LaunchOpt[] }
type Settings = { api: string; library: string; connections: number; speed_limit_kbps: number; close_on_launch: boolean; auto_update: boolean; gpu_ui: boolean }
type Snap = {
  settings: Settings; installs: Record<string, Rec>; catalog: { cdn: string; games: Game[] }; online: boolean
  queue: { slug: string; kind: string }[]; current: { slug: string; kind: string } | null; running: string[]; errors: Record<string, string>
  setup: string[]; blocked: Record<string, string>
  system: { gpu: { name: string; brand: string; vram_mb: number } | null; gpus: { name: string; brand: string; vram_mb: number }[]; ram_mb: number }
  account: { username: string } | null; auth_notice: string | null
  launcher: { version: string; update: { version: string; notes?: string; required: boolean; state: 'downloading' | 'ready' | 'error'; error?: string } | null }
}
type Prog = { slug: string; kind: string; phase: string; part?: string; dl_done: number; dl_total: number; disk_done: number; disk_total: number; speed: number; eta: number }

let S: Snap
document.title = BRAND.name
{ const tb = document.querySelector('.tb-brand'); if (tb) tb.innerHTML = `${BRAND.icon}<b>${BRAND.wordmark}</b>` }
let P: Prog | null = null
const view = document.getElementById('view')!

// ---------------------------------------------------------------- utils
const esc = (v: unknown) => String(v ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]!)
const cssUrl = (u?: string) => (u ? `background-image:url('${encodeURI(u).replace(/'/g, '%27')}')` : '')
function bytes(n: number) {
  const u = ['B', 'KB', 'MB', 'GB', 'TB']; let i = 0
  while (n >= 1024 && i < 4) { n /= 1024; i++ }
  return `${n.toFixed(i >= 3 ? 2 : i ? 1 : 0)} ${u[i]}`
}
function eta(s: number) {
  if (!s) return '—'
  if (s < 60) return `${s}s`
  if (s < 3600) return `${Math.floor(s / 60)}m ${s % 60}s`
  return `${Math.floor(s / 3600)}h ${Math.floor((s % 3600) / 60)}m`
}
const SYMBOL = BRAND.mark
const ICON: Record<string, string> = {
  play: '<path d="M7 4v16l13-8z" fill="currentColor" stroke="none"/>',
  dl: '<path d="M12 4v12M7 11l5 5 5-5M4 20h16"/>',
  more: '<circle cx="5" cy="12" r="1.5" fill="currentColor"/><circle cx="12" cy="12" r="1.5" fill="currentColor"/><circle cx="19" cy="12" r="1.5" fill="currentColor"/>',
  check: '<path d="M4 12l5 5L20 6"/>', folder: '<path d="M3 6a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>',
  trash: '<path d="M3 6h18M8 6V4h8v2M19 6l-1 14H6L5 6"/>', pause: '<path d="M8 5v14M16 5v14"/>', x: '<path d="M6 6l12 12M18 6 6 18"/>',
  alert: '<circle cx="12" cy="12" r="9"/><path d="M12 8v5M12 16h.01"/>',
  eye: '<path d="M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7S2 12 2 12z"/><circle cx="12" cy="12" r="3"/>',
  eyeoff: '<path d="M10.6 5.1A10.8 10.8 0 0 1 12 5c6.4 0 10 7 10 7a17 17 0 0 1-2.4 3.3M6.6 6.6C3.9 8.3 2 12 2 12s3.6 7 10 7a9.7 9.7 0 0 0 5.4-1.6M9.9 9.9a3 3 0 0 0 4.2 4.2M3 3l18 18"/>',
  lock: '<rect x="4" y="11" width="16" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/>',
  out: '<path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4M16 17l5-5-5-5M21 12H9"/>', refresh: '<path d="M21 12a9 9 0 1 1-3-6.7L21 8M21 3v5h-5"/>',
  muted: '<path d="M11 5 6 9H3v6h3l5 4z"/><path d="m22 9-6 6M16 9l6 6"/>', sound: '<path d="M11 5 6 9H3v6h3l5 4z"/><path d="M15.5 8.5a5 5 0 0 1 0 7M19 5a10 10 0 0 1 0 14"/>',
  info: '<circle cx="12" cy="12" r="9"/><path d="M12 11v5M12 8h.01"/>', gauge: '<path d="M4 18a9 9 0 1 1 16 0"/><path d="m12 14 4-5"/>',
  left: '<path d="m15 6-6 6 6 6"/>', right: '<path d="m9 6 6 6-6 6"/>',
}
const icon = (n: string) => `<svg class="i" viewBox="0 0 24 24" aria-hidden="true">${ICON[n]}</svg>`

function toast(msg: string, bad = false) {
  const t = document.createElement('div')
  t.className = 'toast' + (bad ? ' bad' : ''); t.setAttribute('role', 'status'); t.textContent = msg
  document.body.append(t); setTimeout(() => t.remove(), 4000)
}
async function call<T = unknown>(cmd: string, args?: Record<string, unknown>): Promise<T | undefined> {
  try { return await invoke<T>(cmd, args) } catch (e) { toast(String(e), true) }
}

// ---------------------------------------------------------------- game status
type Status = 'install' | 'play' | 'update' | 'resume' | 'active' | 'queued' | 'playing' | 'setup' | 'offline' | 'noaccess' | 'blocked'
function status(slug: string): Status {
  const rec = S.installs[slug]
  const game = S.catalog.games.find(g => g.slug === slug)
  if (S.setup?.includes(slug)) return 'setup'
  if (S.running.includes(slug)) return 'playing'
  if (S.current?.slug === slug) return 'active'
  if (S.queue.some(q => q.slug === slug)) return 'queued'
  if (S.blocked?.[slug]) return 'blocked'
  if (!rec) return S.online && game ? 'install' : 'offline'
  if (S.online && !game) return 'noaccess'
  if (!rec.build) return 'resume'
  if (game && (rec.build !== game.build.id || (rec.runner_build ?? null) !== (game.runner?.id ?? null))) return 'update'
  return 'play'
}
function activeLabel(v: number) {
  const n = Math.floor(v * 100)
  if (S.current?.kind !== 'verify') return `${icon('pause')}${n}%`
  return `${icon('x')}${P?.phase === 'repairing' ? 'Repairing' : 'Checking'} ${n}%`
}
function pct(p: Prog | null) {
  if (!p) return 0
  if (p.phase === 'verifying') return p.disk_total ? p.disk_done / p.disk_total : 0
  if (p.dl_total) return Math.min(1, p.dl_done / p.dl_total)
  return p.disk_total ? p.disk_done / p.disk_total : 0
}
/** Download size of everything a game needs: game files + runner. */
const sizeOf = (g: Game) => g.build.size + (g.runner?.size ?? 0)
const phaseLabel = (p: Prog | null) => {
  const base = PHASE[p?.phase ?? 'preparing'] ?? 'Working'
  return p?.part === 'runner' ? `${base} runner` : base
}
const PHASE: Record<string, string> = { preparing: 'Preparing', downloading: 'Downloading', finalizing: 'Finishing up', verifying: 'Checking files', repairing: 'Repairing' }

/** Extra launch buttons the publisher added (e.g. "Play DX11", "Settings"). */
const launchOptions = (slug: string): LaunchOpt[] => S.catalog.games.find(g => g.slug === slug)?.launch_options ?? S.installs[slug]?.launch_options ?? []
function optionButtons(slug: string) {
  if (status(slug) !== 'play') return ''
  return launchOptions(slug).map((o, i) => `<button class="btn ghost opt" data-act="play" data-slug="${slug}" data-opt="${i}">${icon('play')}${esc(o.label)}</button>`).join('')
}

function primaryButton(slug: string) {
  const st = status(slug)
  const p = P?.slug === slug ? P : null
  switch (st) {
    case 'play': return `<button class="btn go" data-act="play" data-slug="${slug}">${icon('play')}Play</button>`
    case 'install': return `<button class="btn go" data-act="install" data-slug="${slug}">${icon('dl')}Install</button>`
    case 'update': return `<button class="btn go" data-act="update" data-slug="${slug}">${icon('dl')}Update</button>`
    case 'resume': return `<button class="btn go" data-act="resume" data-slug="${slug}">${icon('dl')}Resume</button>`
    case 'queued': return `<button class="btn go busy" data-act="cancel" data-slug="${slug}"><span>Queued · cancel</span></button>`
    case 'playing': return `<button class="btn go playing" disabled aria-disabled="true">Playing</button>`
    case 'setup': return `<button class="btn go playing" disabled aria-disabled="true">Setting up…</button>`
    case 'blocked': return `<button class="btn go" disabled title="${esc(S.blocked[slug])}">${icon('lock')}Not supported</button>`
    case 'offline': return `<button class="btn go" disabled>Offline</button>`
    case 'noaccess': return `<button class="btn go" disabled title="Your account doesn't include this game">${icon('lock')}No access</button>`
    case 'active': return `<button class="btn go busy" data-act="pause" data-slug="${slug}" data-live="btn" style="--p:${pct(p)}" ${S.current?.kind === 'verify' ? 'aria-label="Stop checking files"' : 'aria-label="Pause"'}><i class="fill"></i><span data-live="btnlabel">${activeLabel(pct(p))}</span></button>`
  }
}

// ---------------------------------------------------------------- views
const reduceMotion = () => matchMedia('(prefers-reduced-motion: reduce)').matches
const GPU_LABEL: Record<string, string> = { nvidia: 'NVIDIA', amd: 'AMD', intel: 'Intel', other: 'Other' }
const gb = (mb: number) => { const g = mb / 1024; return `${g >= 10 || g % 1 < 0.05 ? Math.round(g) : g.toFixed(1)} GB` }
/** Paragraphs from the publisher's text (blank line = new paragraph). */
const paras = (t: string) => esc(t).split(/\n\s*\n/).map(p => `<p>${p.replace(/\n/g, '<br>')}</p>`).join('')
const chips = (list: string[] | undefined, cls = '') => list?.length ? `<div class="chips ${cls}">${list.map(x => `<span class="chip">${esc(x)}</span>`).join('')}</div>` : ''
const stub = (slug: string): Game => {
  const r = S.installs[slug]
  return { slug, title: r?.title ?? slug, tagline: '', description: '', exe: r?.exe ?? '', args: '', build: { id: r?.build ?? '', version: r?.version ?? '', notes: '', created: 0, size: r?.size ?? 0, manifest: '' } }
}
const findGame = (slug: string) => S.catalog.games.find(g => g.slug === slug)

function statusEyebrow(g: Game, rec: Rec | undefined) {
  const st = status(g.slug)
  if (st === 'update') return `<span class="y">Update ${esc(g.build.version)} available</span>`
  if (st === 'playing') return '<span class="y">Playing now</span>'
  if (st === 'active') return `<span class="y">${phaseLabel(P)}</span>`
  if (rec?.build) return `Installed · v${esc(rec.version)}`
  return g.released ? `Released ${esc(g.released)}` : 'Available now'
}

/** Big banner at the top of a game page: trailer (muted) or banner picture, title, buttons. */
function hero(g: Game, rec: Rec | undefined) {
  const err = S.errors[g.slug] ?? S.blocked?.[g.slug]
  const installed = rec?.build
  // the banner trailer only plays by itself with hardware-accelerated UI: drawn by the CPU, a
  // full-window video is too heavy for many PCs (it still plays from the gallery when clicked)
  const video = g.trailer && !reduceMotion() && S.settings.gpu_ui
  return `
  <section class="hero">
    ${video ? `<video class="bg vid" data-keep="hero:${esc(g.trailer)}" src="${esc(g.trailer)}" ${g.hero ? `poster="${esc(g.hero)}"` : ''} autoplay muted loop playsinline preload="auto" aria-hidden="true"></video>` : g.hero ? `<div class="bg" style="${cssUrl(g.hero)}"></div>` : `<div class="mark">${SYMBOL}</div>`}
    <div class="shade"></div>
    <div class="inner">
      <p class="eyebrow">${statusEyebrow(g, rec)}</p>
      ${g.logo ? `<img class="logo" src="${esc(g.logo)}" alt="${esc(g.title)}">` : `<h1 class="display">${esc(g.title)}</h1>`}
      ${g.tagline ? `<p class="tag">${esc(g.tagline)}</p>` : ''}
      ${chips(g.genres, 'on-hero')}
      <div class="actions">
        ${primaryButton(g.slug)}${optionButtons(g.slug)}${moreMenu(g.slug)}
      </div>
      ${err ? `<div class="err" role="alert">${icon('alert')}<span>${esc(err)}</span></div>` : ''}
      <div class="meta">
        <div>Version<b>${esc(g.build.version)}</b></div>
        <div>Download<b class="num">${bytes(sizeOf(g))}</b></div>
        ${g.developer ? `<div>Developer<b>${esc(g.developer)}</b></div>` : ''}
        ${installed && rec!.build !== g.build.id ? `<div>Installed<b>v${esc(rec!.version)}</b></div>` : ''}
      </div>
    </div>
    ${video ? `<div class="vidctl"><button class="btn icon sm glass" data-act="vid-sound" aria-label="Turn sound on" aria-pressed="false">${icon('muted')}</button><button class="btn icon sm glass" data-act="vid-pause" aria-label="Pause trailer">${icon('pause')}</button></div>` : ''}
  </section>`
}

function moreMenu(slug: string) {
  const rec = S.installs[slug]
  if (!rec) return ''
  return `<div class="menu"><button class="btn icon" data-act="menu" data-slug="${slug}" aria-label="More options" aria-haspopup="true">${icon('more')}</button></div>`
}

function menuItems(slug: string, withPlay = false) {
  const rec = S.installs[slug]
  const st = status(slug)
  const busy = st === 'active' || st === 'queued' || st === 'playing' || st === 'setup'
  return [
    withPlay && st === 'play' ? `<button data-act="play" data-slug="${slug}">${icon('play')}Play</button>` : '',
    ...(st === 'play' ? launchOptions(slug).map((o, i) => `<button data-act="play" data-slug="${slug}" data-opt="${i}">${icon('play')}${esc(o.label)}</button>`) : []),
    rec?.build ? `<button data-act="verify" data-slug="${slug}" ${busy ? 'disabled' : ''}>${icon('check')}Verify files</button>` : '',
    `<button data-act="folder" data-slug="${slug}">${icon('folder')}Open install folder</button>`,
    rec && !rec.build ? `<button data-act="cancel" data-slug="${slug}" class="danger">${icon('x')}Cancel download</button>` : '',
    rec?.build ? `<button data-act="uninstall" data-slug="${slug}" class="danger" ${busy ? 'disabled' : ''}>${icon('trash')}Uninstall</button>` : '',
  ].join('')
}

function openMenu(btn: HTMLElement, slug: string) {
  document.querySelector('.menu-list')?.remove()
  const items = menuItems(slug)
  const list = document.createElement('div')
  list.className = 'menu-list'; list.setAttribute('role', 'menu'); list.innerHTML = items
  btn.parentElement!.append(list)
  ;(list.querySelector('button') as HTMLElement)?.focus()
  setTimeout(() => document.addEventListener('click', () => list.remove(), { once: true }))
}

const CARD_LABEL = (g: Game, st: Status): string => ({ play: 'Ready to play', install: bytes(sizeOf(g)), update: 'Update available', resume: 'Paused', active: P ? phaseLabel(P) : 'Working…', queued: 'Queued', playing: 'Playing now', setup: 'Setting up', offline: 'Offline', noaccess: 'No access', blocked: 'Not supported on this PC' } as Record<Status, string>)[st]

/** Cover tile. Hovering shows the tagline and a quick Play / Install button. */
function card(g: Game) {
  const rec = S.installs[g.slug]
  const st = status(g.slug)
  const quick = st === 'play' ? `<button class="qa" data-act="play" data-slug="${g.slug}" aria-label="Play ${esc(g.title)}">${icon('play')}</button>`
    : st === 'install' ? `<button class="qa" data-act="install" data-slug="${g.slug}" aria-label="Install ${esc(g.title)}">${icon('dl')}</button>`
    : st === 'update' ? `<button class="qa" data-act="update" data-slug="${g.slug}" aria-label="Update ${esc(g.title)}">${icon('dl')}</button>` : ''
  return `<div class="gc" data-slug="${g.slug}">
    <a class="art" href="#/game/${g.slug}" style="${cssUrl(g.cover)}" ${rec?.build ? 'title="Right-click for more options"' : ''} aria-label="${esc(g.title)}">
      ${g.cover ? '' : `<div class="ph">${BRAND.cardMark}</div><div class="ph-title">${esc(g.title)}</div>`}
      <div class="over">${g.tagline ? `<p>${esc(g.tagline)}</p>` : ''}${chips(g.genres?.slice(0, 3))}</div>
      ${['update', 'active', 'playing', 'queued'].includes(st) ? `<span class="flag">${st === 'update' ? 'Update' : st === 'playing' ? 'Playing' : st === 'queued' ? 'Queued' : `<span data-live="cardpct">${Math.floor(pct(P) * 100)}%</span>`}</span>` : ''}
    </a>
    ${quick}
    ${st === 'active' ? `<div class="mini"><i data-live="mini" style="--p:${pct(P)}"></i></div>` : ''}
    <a class="info" href="#/game/${g.slug}" tabindex="-1"><b>${esc(g.title)}</b><span class="${['update', 'playing', 'active'].includes(st) ? 'y' : ''}">${rec || st !== 'install' ? CARD_LABEL(g, st) : [g.genres?.[0], bytes(sizeOf(g))].filter(Boolean).join(' · ')}</span></a>
  </div>`
}

// ---- store: featured carousel, what's new, all games
let featIdx = 0
let featPaused = false
let genre = ''
function vStore() {
  const games = S.catalog.games
  if (!games.length) return emptyState(S.online ? 'No games yet.' : 'You’re offline.', S.online ? `Your account doesn’t have any games yet. Games ${BRAND.team} adds to your account show up here.` : 'Connect to the internet to see the store.', `<button class="btn" data-act="refresh">${icon('refresh')}Check again</button>`)
  featIdx %= games.length
  const genres = [...new Set(games.flatMap(g => g.genres ?? []))].sort()
  if (genre && !genres.includes(genre)) genre = ''
  const shown = genre ? games.filter(g => g.genres?.includes(genre)) : games
  const recent = [...games].filter(g => g.build.created).sort((a, b) => b.build.created - a.build.created).slice(0, 3)
  return `
  <section class="feat" aria-roledescription="carousel" aria-label="Featured games">
    ${games.map((g, i) => `<div class="slide ${i === featIdx ? 'on' : ''}" aria-hidden="${i !== featIdx}" ${i === featIdx ? '' : 'inert'} aria-roledescription="slide" aria-label="${i + 1} of ${games.length}">
      ${g.hero ? `<div class="bg" style="${cssUrl(g.hero)}"></div>` : `<div class="mark">${SYMBOL}</div>`}
      <div class="shade"></div>
      <div class="inner">
        <p class="eyebrow">${i === 0 ? 'Featured' : 'In your library'} · ${statusEyebrow(g, S.installs[g.slug])}</p>
        ${g.logo ? `<img class="logo" src="${esc(g.logo)}" alt="${esc(g.title)}">` : `<h1 class="display">${esc(g.title)}</h1>`}
        ${g.tagline ? `<p class="tag">${esc(g.tagline)}</p>` : ''}
        ${chips(g.genres, 'on-hero')}
        <div class="actions">${primaryButton(g.slug)}<a class="btn ghost glass" href="#/game/${g.slug}" style="min-height:56px">${icon('info')}Details</a></div>
      </div>
    </div>`).join('')}
    ${games.length > 1 ? `<div class="rail" role="group" aria-label="Choose a featured game">
      <button class="btn icon sm glass" data-act="feat-pause" aria-label="${featPaused ? 'Play slideshow' : 'Pause slideshow'}">${icon(featPaused ? 'play' : 'pause')}</button>
      ${games.map((g, i) => `<button class="pip ${i === featIdx ? 'on' : ''}" data-act="feat" data-i="${i}" aria-label="Show ${esc(g.title)}" aria-current="${i === featIdx}" style="${cssUrl(g.cover ?? g.hero)}"><span>${esc(g.title)}</span><i></i></button>`).join('')}
    </div>` : ''}
  </section>
  <div class="page">
    ${recent.length ? `<div class="shelf-head"><h2>What’s new</h2></div>
    <div class="news">${recent.map(g => `<a class="nw" href="#/game/${g.slug}">
      <div class="pic" style="${cssUrl(g.hero ?? g.screenshots?.[0] ?? g.cover)}"></div>
      <div class="txt"><p class="eyebrow">${esc(g.title)} · ${when(g.build.created)}</p><b>Version ${esc(g.build.version)}</b><p class="muted">${esc((g.build.notes || g.tagline || 'New version available.').slice(0, 140))}</p></div></a>`).join('')}</div>` : ''}
    <div class="shelf-head"><h2>${genre ? esc(genre) : 'All games'} <span class="muted num">${shown.length}</span></h2>
      ${genres.length > 1 ? `<div class="filters" role="group" aria-label="Filter by genre"><button class="fchip ${genre ? '' : 'on'}" data-act="genre" data-g="" aria-pressed="${!genre}">All</button>${genres.map(x => `<button class="fchip ${x === genre ? 'on' : ''}" data-act="genre" data-g="${esc(x)}" aria-pressed="${x === genre}">${esc(x)}</button>`).join('')}</div>` : ''}
    </div>
    <div class="grid">${shown.map(card).join('')}</div>
  </div>`
}

// ---- game page: banner, gallery, about, what's new, details, PC check
const galIdx: Record<string, number> = {}
type Media = { kind: 'video' | 'image'; src: string; thumb: string }
function mediaOf(g: Game): Media[] {
  const m: Media[] = []
  if (g.trailer) m.push({ kind: 'video', src: g.trailer, thumb: g.hero ?? g.screenshots?.[0] ?? g.cover ?? '' })
  for (const s of g.screenshots ?? []) m.push({ kind: 'image', src: s, thumb: s })
  return m
}
function gallery(g: Game) {
  const m = mediaOf(g)
  if (!m.length) return ''
  const i = Math.min(galIdx[g.slug] ?? 0, m.length - 1)
  const cur = m[i]
  return `<section class="gal" aria-label="Trailer and screenshots">
    <div class="view">${cur.kind === 'video'
      ? `<video data-keep="gal:${esc(cur.src)}" src="${esc(cur.src)}" poster="${esc(cur.thumb)}" controls preload="none" playsinline></video>`
      : `<button class="shot" data-act="lightbox" data-i="${i}" aria-label="Show full size" style="${cssUrl(cur.src)}"></button>`}</div>
    ${m.length > 1 ? `<div class="thumbs" role="tablist" aria-label="Media">${m.map((x, j) => `<button role="tab" aria-selected="${j === i}" class="${j === i ? 'on' : ''}" data-act="gal" data-i="${j}" style="${cssUrl(x.thumb)}" aria-label="${x.kind === 'video' ? 'Trailer' : `Screenshot ${j + (m[0].kind === 'video' ? 0 : 1)}`}">${x.kind === 'video' ? icon('play') : ''}</button>`).join('')}</div>` : ''}
  </section>`
}

function pcCheck(g: Game) {
  const r = g.requirements
  const sy = S.system
  if (!r || (!r.gpus?.length && !r.min_vram_mb && !r.min_ram_mb) || !sy) return ''
  const brand = sy.gpu?.brand ?? 'other'
  const rows: [boolean, string, string][] = []
  if (r.gpus?.length) rows.push([r.gpus.includes(brand), 'Graphics card', `${r.gpus.map(x => GPU_LABEL[x] ?? x).join(' or ')} · you have ${esc(sy.gpu?.name ?? 'none found')}`])
  if (r.min_vram_mb) rows.push([(sy.gpu?.vram_mb ?? 0) >= r.min_vram_mb, 'Video memory', `${gb(r.min_vram_mb)} or more · you have ${sy.gpu?.vram_mb ? gb(sy.gpu.vram_mb) : 'unknown'}`])
  if (r.min_ram_mb) rows.push([sy.ram_mb >= r.min_ram_mb, 'Memory (RAM)', `${gb(r.min_ram_mb)} or more · you have ${gb(sy.ram_mb)}`])
  const ok = rows.every(x => x[0])
  return `<div class="panel req ${ok ? 'ok' : 'bad'}"><h3>${icon(ok ? 'check' : 'alert')}${ok ? 'Your PC can run this' : 'Your PC doesn’t meet the requirements'}</h3>
    ${rows.map(([pass, k, v]) => `<div class="rq ${pass ? 'pass' : 'fail'}">${icon(pass ? 'check' : 'x')}<div><b>${k}</b><span>${v}</span></div></div>`).join('')}
    ${!ok && r.message ? `<p class="muted small" style="margin:10px 0 0">${esc(r.message)}</p>` : ''}</div>`
}

function vGame(slug: string) {
  const g = findGame(slug)
  const rec = S.installs[slug]
  if (!g && !rec) return emptyState('Not found.', 'This game is no longer in the store.', '<a class="btn" href="#/">Back to store</a>')
  const game: Game = g ?? stub(slug)
  const facts: [string, string][] = [
    ['Developer', game.developer ?? ''], ['Publisher', game.publisher ?? ''], ['Release date', game.released ?? ''],
    ['Latest version', game.build.version], ['Download size', bytes(sizeOf(game))],
    ['Updated', game.build.created ? new Date(game.build.created * 1000).toLocaleDateString() : ''],
    ['Runner', game.runner?.version ?? ''],
  ]
  return `${hero(game, rec)}
  <div class="page cols">
    <div class="main-col">
      ${gallery(game)}
      <section><h2>About</h2>
        <div class="prose">${game.description ? paras(game.description) : '<p class="muted">No description yet.</p>'}</div></section>
      ${game.build.notes ? `<section class="notes"><p class="eyebrow">What’s new in ${esc(game.build.version)}${game.build.created ? ` · ${when(game.build.created)}` : ''}</p><div class="prose">${paras(game.build.notes)}</div></section>` : ''}
    </div>
    <aside class="side-col">
      <div class="panel"><h3>Details</h3>
        <div class="facts">${facts.filter(f => f[1]).map(([k, v]) => `<div><span>${k}</span><span class="${k === 'Download size' ? 'num' : ''}">${esc(v)}</span></div>`).join('')}</div>
        ${game.genres?.length ? `<div class="facts-g"><span class="muted small">Genres</span>${chips(game.genres)}</div>` : ''}
      </div>
      ${pcCheck(game)}
      ${rec ? `<div class="panel"><h3>On this PC</h3><div class="facts">
        <div><span>Installed in</span><span class="sel">${esc(rec.dir)}</span></div>
        ${rec.build ? `<div><span>Installed version</span><span>${esc(rec.version)}</span></div>` : '<div><span>Status</span><span>Download not finished</span></div>'}
        ${rec.runner_build ? `<div><span>Installed runner</span><span>${esc(rec.runner_version)}</span></div>` : ''}
        ${rec.build ? `<div><span>Size</span><span class="num">${bytes(rec.size + (rec.runner_size ?? 0))}</span></div>` : ''}
        ${rec.build ? `<div><span>Files checked</span><span>${rec.verified_at ? `${when(rec.verified_at)} · ${rec.verify_repaired ? `${rec.verify_repaired} repaired` : 'all OK'}` : 'Never'}</span></div>` : ''}
      </div>${rec.build ? manage(slug) : ''}</div>` : ''}
    </aside>
  </div>`
}

function when(t: number) {
  const s = Date.now() / 1000 - t
  if (s < 90) return 'just now'
  if (s < 3600) return `${Math.floor(s / 60)} min ago`
  if (s < 86400) return `${Math.floor(s / 3600)} h ago`
  if (s < 86400 * 7) return `${Math.floor(s / 86400)} day${s < 86400 * 2 ? '' : 's'} ago`
  return new Date(t * 1000).toLocaleDateString()
}

function manage(slug: string) {
  const st = status(slug)
  const busy = st === 'active' || st === 'queued' || st === 'playing' || st === 'setup'
  const why = st === 'playing' || st === 'setup' ? 'Close the game first' : busy ? 'Wait for the current task to finish' : ''
  return `<div class="manage">
    <button class="btn" data-act="verify" data-slug="${slug}" ${busy ? `disabled title="${why}"` : 'title="Checks every file and re-downloads only what is missing or damaged. Try this if the game crashes or won’t start."'}>${icon('check')}Verify files</button>
    <button class="btn" data-act="folder" data-slug="${slug}">${icon('folder')}Open folder</button>
    <button class="btn danger" data-act="uninstall" data-slug="${slug}" ${busy ? `disabled title="${why}"` : ''}>${icon('trash')}Uninstall</button>
  </div>`
}

// ---- library
let libFilter: 'all' | 'ready' | 'updates' | 'busy' = 'all'
function vLibrary() {
  const slugs = Object.keys(S.installs)
  if (!slugs.length) return emptyState('Nothing installed.', 'Pick a game from the store to get started.', '<a class="btn go" href="#/">Browse the store</a>')
  const games = slugs.map(s => findGame(s) ?? stub(s))
  const is = (g: Game, f: typeof libFilter) => {
    const st = status(g.slug)
    return f === 'all' || (f === 'ready' && st === 'play') || (f === 'updates' && st === 'update') || (f === 'busy' && ['active', 'queued', 'resume'].includes(st))
  }
  const count = (f: typeof libFilter) => games.filter(g => is(g, f)).length
  if (libFilter !== 'all' && !count(libFilter)) libFilter = 'all'
  const total = slugs.reduce((a, s) => a + (S.installs[s].size ?? 0) + (S.installs[s].runner_size ?? 0), 0)
  const tab = (f: typeof libFilter, label: string) => count(f) || f === 'all' ? `<button class="fchip ${libFilter === f ? 'on' : ''}" data-act="libf" data-f="${f}" aria-pressed="${libFilter === f}">${label} <span class="num">${count(f)}</span></button>` : ''
  return `<div class="page"><p class="eyebrow">${slugs.length} game${slugs.length > 1 ? 's' : ''} · ${bytes(total)} on this PC</p><h1>Library</h1>
    <div class="filters" role="group" aria-label="Show" style="margin-bottom:24px">${tab('all', 'All')}${tab('ready', 'Ready to play')}${tab('updates', 'Updates')}${tab('busy', 'Downloading')}</div>
    <div class="grid">${games.filter(g => is(g, libFilter)).map(card).join('')}</div></div>`
}

// ---- downloads
const speedHist: number[] = []
function spark() {
  const n = 90, h = speedHist.slice(-n)
  if (h.length < 2) return ''
  const max = Math.max(...h, 1)
  const pts = h.map((v, i) => `${(i / (n - 1)) * 300},${48 - (v / max) * 44}`).join(' ')
  return `<polyline points="${pts}" /><polygon points="0,48 ${pts} ${((h.length - 1) / (n - 1)) * 300},48" />`
}
const LIMITS = [0, 1024, 2048, 5120, 10240, 20480, 51200]
const limitLabel = (k: number) => k ? `${k >= 1024 ? +(k / 1024).toFixed(1) + ' MB/s' : k + ' KB/s'}` : 'Unlimited'
function limitSelect(id: string) {
  const cur = S.settings.speed_limit_kbps
  const opts = LIMITS.includes(cur) ? LIMITS : [...LIMITS, cur].sort((a, b) => a - b)
  return `<select id="${id}" class="lim" data-act="limit" aria-label="Download speed limit">${opts.map(k => `<option value="${k}" ${k === cur ? 'selected' : ''}>${limitLabel(k)}</option>`).join('')}<option value="custom">Custom…</option></select>`
}
function vDownloads() {
  const cur = S.current
  const title = (s: string) => findGame(s)?.title ?? S.installs[s]?.title ?? s
  const paused = Object.entries(S.installs).filter(([s, r]) => (!r.build || r.pending) && cur?.slug !== s && !S.queue.some(q => q.slug === s))
  const p = P?.slug === cur?.slug ? P : null
  const cg = cur ? findGame(cur.slug) : undefined
  const limited = S.settings.speed_limit_kbps > 0
  const active = cur ? `
    <div class="dl">
      ${cg?.hero ? `<div class="bg" style="${cssUrl(cg.hero)}"></div>` : ''}
      <div class="dl-in">
        <div class="dl-top">
          <div class="cover" style="${cssUrl(cg?.cover ?? cg?.hero)}">${cg?.cover || cg?.hero ? '' : BRAND.cardMark}</div>
          <div class="grow"><p class="eyebrow" data-live="phase">${phaseLabel(p)}${cur.kind === 'update' && p?.part !== 'runner' ? ' update' : ''}</p><p class="title">${esc(title(cur.slug))}</p>
            ${cg ? `<p class="muted small" style="margin:4px 0 0">Version ${esc(cg.build.version)}${cg.runner ? ` · runner ${esc(cg.runner.version)}` : ''}</p>` : ''}</div>
          <div class="pct num" data-live="pct">${Math.floor(pct(p) * 100)}%</div>
        </div>
        <div class="bar" role="progressbar" aria-label="Progress"><i data-live="bar" style="--p:${pct(p)}"></i></div>
        <div class="dl-mid">
          <div class="stats">
            <div><span>Speed</span><b class="num" data-live="speed">${p ? bytes(p.speed) + '/s' : '—'}</b></div>
            <div><span>Time left</span><b class="num" data-live="eta">${eta(p?.eta ?? 0)}</b></div>
            <div><span>Downloaded</span><b class="num" data-live="amount">${p ? `${bytes(p.dl_done)} / ${bytes(p.dl_total)}` : '—'}</b></div>
          </div>
          <svg class="spark" viewBox="0 0 300 48" preserveAspectRatio="none" aria-hidden="true" data-live="spark">${spark()}</svg>
        </div>
        <div class="dl-bot">
          <label class="limwrap ${limited ? 'on' : ''}">${icon('gauge')}<span>Speed limit</span>${limitSelect('limq')}</label>
          <div class="row">
            ${cur.kind !== 'verify' ? `<button class="btn" data-act="pause" data-slug="${cur.slug}">${icon('pause')}Pause</button>` : ''}
            <button class="btn danger" data-act="${cur.kind === 'verify' ? 'pause' : 'cancel'}" data-slug="${cur.slug}">${icon('x')}${cur.kind === 'verify' ? 'Stop' : 'Cancel'}</button>
          </div>
        </div>
      </div>
    </div>` : ''
  const row = (s: string, sub: string, btns: string) => `<div class="li"><div class="thumb" style="${cssUrl(findGame(s)?.cover ?? findGame(s)?.hero)}"></div><div class="grow"><b>${esc(title(s))}</b><span class="muted" style="font-size:13px">${sub}</span>${S.errors[s] ? `<div class="err" style="margin-top:4px">${icon('alert')}${esc(S.errors[s])}</div>` : ''}</div>${btns}</div>`
  const queue = S.queue.map(q => row(q.slug, q.kind === 'verify' ? 'Verify files' : q.kind === 'update' ? 'Update' : 'Download', `<button class="btn sm ghost" data-act="cancel" data-slug="${q.slug}">${icon('x')}Remove</button>`)).join('')
  const pausedHtml = paused.map(([s, r]) => row(s, r.build ? 'Update paused' : 'Download paused', `<button class="btn sm" data-act="resume" data-slug="${s}">${icon('dl')}Resume</button><button class="btn sm ghost" data-act="cancel" data-slug="${s}" aria-label="Cancel">${icon('x')}</button>`)).join('')
  if (!cur && !queue && !pausedHtml) return emptyState('All caught up.', 'Downloads and updates show up here.', '<a class="btn" href="#/library">Go to library</a>')
  return `<div class="page"><p class="eyebrow">Downloads</p><div class="headrow"><h1>${cur ? 'In progress' : 'Paused'}</h1>${!cur ? `<label class="limwrap ${limited ? 'on' : ''}">${icon('gauge')}<span>Speed limit</span>${limitSelect('limq')}</label>` : ''}</div>
    ${active}
    ${queue ? `<h2 style="margin-top:40px">Up next</h2><div class="list">${queue}</div>` : ''}
    ${pausedHtml ? `<h2 style="margin-top:40px">Paused</h2><div class="list">${pausedHtml}</div>` : ''}
  </div>`
}

/** Ask for a custom limit in MB/s. */
async function customLimit() {
  const v = prompt('Download speed limit in MB/s (0 = unlimited):', String(+(S.settings.speed_limit_kbps / 1024).toFixed(2)))
  if (v == null) return render()
  const mb = Number(v.replace(',', '.'))
  if (!Number.isFinite(mb) || mb < 0) { toast('Enter a number, like 2.5', true); return render() }
  await call('set_speed_limit', { kbps: Math.round(mb * 1024) })
}

// ---- lightbox for screenshots
function lightbox(slug: string, start: number) {
  const g = findGame(slug); if (!g) return
  const pics = mediaOf(g).filter(m => m.kind === 'image')
  const offset = g.trailer ? 1 : 0
  let i = Math.max(0, start - offset)
  const root = document.createElement('div')
  root.className = 'lightbox'; root.setAttribute('role', 'dialog'); root.setAttribute('aria-modal', 'true'); root.setAttribute('aria-label', 'Screenshots')
  const paint = () => {
    root.innerHTML = `<img src="${esc(pics[i].src)}" alt="Screenshot ${i + 1} of ${pics.length}">
      <p class="cap num">${i + 1} / ${pics.length}</p>
      <button class="btn icon glass lb-x" aria-label="Close">${icon('x')}</button>
      ${pics.length > 1 ? `<button class="btn icon glass lb-prev" aria-label="Previous">${icon('left')}</button><button class="btn icon glass lb-next" aria-label="Next">${icon('right')}</button>` : ''}`
    ;(root.querySelector('.lb-x') as HTMLElement).onclick = close
    const prev = root.querySelector('.lb-prev') as HTMLElement | null, next = root.querySelector('.lb-next') as HTMLElement | null
    if (prev) prev.onclick = () => go(-1)
    if (next) next.onclick = () => go(1)
  }
  const go = (d: number) => { i = (i + d + pics.length) % pics.length; paint(); (root.querySelector(d < 0 ? '.lb-prev' : '.lb-next') as HTMLElement)?.focus() }
  const close = () => { root.remove(); document.removeEventListener('keydown', key) }
  const key = (e: KeyboardEvent) => { if (e.key === 'Escape') close(); else if (e.key === 'ArrowLeft') go(-1); else if (e.key === 'ArrowRight') go(1) }
  root.onclick = e => { if (e.target === root) close() }
  document.addEventListener('keydown', key)
  document.body.append(root)
  paint()
  ;(root.querySelector('.lb-x') as HTMLElement).focus()
}

function pcLine() {
  const sy = S.system
  if (!sy) return ''
  const gpu = sy.gpu ? `${esc(sy.gpu.name)}${sy.gpu.vram_mb ? ` · ${gb(sy.gpu.vram_mb)}` : ''}` : 'No graphics card found'
  const others = sy.gpus.filter(g => g.name !== sy.gpu?.name).map(g => esc(g.name))
  return `Graphics: <b style="color:var(--white)">${gpu}</b>${others.length ? ` (also ${others.join(', ')})` : ''}<br>Memory: <b style="color:var(--white)">${gb(sy.ram_mb)}</b>`
}

function vSettings() {
  const s = S.settings
  const sw = (id: string, on: boolean) => `<label class="switch"><input type="checkbox" id="${id}" ${on ? 'checked' : ''}><span></span></label>`
  return `<div class="page" style="max-width:980px"><p class="eyebrow">Preferences</p><h1>Settings</h1>
    <div class="set"><div><span class="t">Account</span><p>Signed in as <b style="color:var(--white)">${esc(S.account?.username)}</b></p></div>
      <div class="row" style="justify-content:flex-end"><button class="btn" data-act="chpw">${icon('lock')}Change password</button><button class="btn danger" data-act="logout">${icon('out')}Sign out</button></div></div>
    <div class="set"><div><label class="t" for="lib">Game library</label><p>New games install into a folder here.</p></div>
      <div class="row"><input type="text" id="lib" value="${esc(s.library)}"><button class="btn" data-act="browse-lib">${icon('folder')}Browse</button></div></div>
    <div class="set"><div><label class="t" for="limq">Download speed limit</label><p>Keep some of your connection for other things. Works right away, also during a download.</p></div>
      <div class="row">${limitSelect('limq')}</div></div>
    <div class="set"><div><label class="t" for="con">Parallel connections</label><p>More can be faster on good connections.</p></div>
      <div class="row"><input type="range" id="con" min="1" max="16" value="${s.connections}"><b class="num" id="conv" style="width:28px;text-align:right">${s.connections}</b></div></div>
    <div class="set"><div><label class="t" for="col">Free memory while playing</label><p>Closes the launcher window when a game starts and reopens it when you quit. Keeps RAM for the game.</p></div>${sw('col', s.close_on_launch)}</div>
    <div class="set"><div><label class="t" for="au">Automatic updates</label><p>Download updates in the background as soon as they’re released.</p></div>${sw('au', s.auto_update)}</div>
    <div class="set"><div><label class="t" for="gpu">Hardware-accelerated UI</label><p>Smoother animations and trailers, but the launcher uses about twice the memory. Applies after restarting the launcher.</p></div>${sw('gpu', s.gpu_ui)}</div>
    <div class="set"><div><span class="t">This PC</span><p>${pcLine()}</p></div><div></div></div>
    <div class="set"><div><span class="t">About</span><p>${esc(BRAND.name)} launcher <b style="color:var(--white)">${esc(S.launcher?.version)}</b>${updLine()}</p></div>
      <div class="row" style="justify-content:flex-end"><button class="btn" data-act="check-upd">${icon('refresh')}Check for updates</button></div></div>
    <div class="set"><div><label class="t" for="api">Server</label><p>Only change this if support asks you to.</p></div><input type="text" id="api" value="${esc(s.api)}"></div>
    <div class="row" style="justify-content:flex-end;border-top:1px solid var(--line);padding-top:24px"><button class="btn go" data-act="save-settings" style="min-width:0">Save</button></div>
  </div>`
}

function updLine() {
  const u = S.launcher?.update
  if (!u) return ' · up to date'
  if (u.state === 'ready') return ` · <span style="color:var(--yellow)">${esc(u.version)} ready — restart to update</span>`
  if (u.state === 'downloading') return ` · downloading ${esc(u.version)}…`
  return ` · <span style="color:var(--danger)">update ${esc(u.version)} failed: ${esc(u.error)}</span>`
}

function emptyState(big: string, sub: string, cta: string) {
  return `<div class="page empty"><p class="display">${esc(big)}</p><p class="muted" style="font-size:17px;margin:0">${esc(sub)}</p>${cta}</div>`
}

// ---------------------------------------------------------------- install dialog
async function installDialog(slug: string) {
  const g = S.catalog.games.find(x => x.slug === slug)!
  const root = document.createElement('div')
  root.className = 'scrim'
  const lib = S.settings.library.replace(/[\\/]+$/, '')
  root.innerHTML = `<div class="modal" role="dialog" aria-modal="true" aria-labelledby="mt">
    <p class="eyebrow">Install</p><h2 id="mt">${esc(g.title)}</h2>
    <p class="muted" style="margin:0 0 24px">Version ${esc(g.build.version)}${g.runner ? ` · runner ${esc(g.runner.version)}` : ''} · ${bytes(sizeOf(g))}</p>
    <label for="dir" style="font-weight:600;font-size:13px">Install location</label>
    <div class="row" style="margin-top:6px"><input type="text" id="dir" value="${esc(lib + '\\' + slug)}"><button class="btn" id="browse">${icon('folder')}</button></div>
    <div class="space"><span>Needs <b class="num">${bytes(sizeOf(g))}</b></span><span id="free" class="num">Checking space…</span></div>
    <div class="row" style="justify-content:flex-end"><button class="btn ghost" id="no">Cancel</button><button class="btn go" id="yes" style="min-width:0">${icon('dl')}Install</button></div>
  </div>`
  document.body.append(root)
  const dir = root.querySelector<HTMLInputElement>('#dir')!
  const close = () => root.remove()
  const check = async () => {
    const info = await invoke<{ free: number }>('disk_info', { path: dir.value })
    const el = root.querySelector('#free')!
    const ok = !info.free || info.free > sizeOf(g)
    el.className = 'num' + (ok ? '' : ' bad')
    el.textContent = info.free ? `${bytes(info.free)} free${ok ? '' : ' — not enough space'}` : ''
  }
  check(); dir.oninput = check
  root.querySelector<HTMLButtonElement>('#yes')!.focus()
  root.onclick = e => { if (e.target === root) close() }
  root.onkeydown = e => { if (e.key === 'Escape') close() }
  root.querySelector<HTMLButtonElement>('#no')!.onclick = close
  root.querySelector<HTMLButtonElement>('#browse')!.onclick = async () => {
    const p = await pickFolder({ directory: true, defaultPath: lib })
    if (typeof p === 'string') { dir.value = p.replace(/[\\/]+$/, '') + '\\' + slug; check() }
  }
  root.querySelector<HTMLButtonElement>('#yes')!.onclick = async () => {
    try { await invoke('install', { slug, dir: dir.value }); close(); location.hash = '#/downloads' } catch (e) { toast(String(e), true) }
  }
}

// ---------------------------------------------------------------- sign in
function vLogin() {
  return `<div class="auth">
    <div class="auth-art" aria-hidden="true"><div class="auth-mark">${SYMBOL}</div><p class="display">${BRAND.slogan}</p></div>
    <div class="auth-side"><form class="auth-form" id="login" novalidate>
      <p class="eyebrow">Welcome back</p>
      <h1>Sign in</h1>
      <div class="note" id="lnote" role="status" ${S.auth_notice ? '' : 'hidden'}>${icon('alert')}<span>${esc(S.auth_notice)}</span></div>
      <label class="lbl" for="lu">Username</label>
      <input id="lu" type="text" autocomplete="username" spellcheck="false" autocapitalize="off" maxlength="64" required>
      <label class="lbl" for="lp">Password</label>
      <div class="pw"><input id="lp" type="password" autocomplete="current-password" maxlength="256" required><button type="button" class="eye" id="leye" aria-label="Show password" aria-pressed="false">${icon('eye')}</button></div>
      <p class="caps" id="lcaps" hidden>Caps Lock is on</p>
      <div class="row rem"><label class="switch"><input type="checkbox" id="lrem" checked><span></span></label><label for="lrem">Keep me signed in on this PC</label></div>
      <div class="err" id="lerr" role="alert" hidden></div>
      <button class="btn go" id="lgo">Sign in</button>
      <p class="muted small" style="margin:20px 0 0">No account yet? Accounts are made by ${BRAND.team} — ask them for yours.</p>
      <details class="srv"><summary>Connection settings</summary>
        <label class="lbl" for="lsrv" style="margin-top:12px">Server</label>
        <div class="row"><input id="lsrv" type="text" value="${esc(S.settings.api)}" spellcheck="false"><button type="button" class="btn" id="lsrvsave">Save</button></div>
      </details>
    </form></div>
  </div>`
}

function bindLogin() {
  const u = document.getElementById('lu') as HTMLInputElement
  const p = document.getElementById('lp') as HTMLInputElement
  const err = document.getElementById('lerr')!
  const go = document.getElementById('lgo') as HTMLButtonElement
  u.focus()
  const eye = document.getElementById('leye')!
  eye.onclick = () => {
    const show = p.type === 'password'
    p.type = show ? 'text' : 'password'
    eye.setAttribute('aria-pressed', String(show)); eye.setAttribute('aria-label', show ? 'Hide password' : 'Show password')
    eye.innerHTML = icon(show ? 'eyeoff' : 'eye'); p.focus()
  }
  const caps = (e: KeyboardEvent) => { document.getElementById('lcaps')!.hidden = !e.getModifierState?.('CapsLock') }
  p.addEventListener('keyup', caps); p.addEventListener('keydown', caps)
  ;[u, p].forEach(i => i.addEventListener('input', () => { err.hidden = true; i.removeAttribute('aria-invalid') }))
  document.getElementById('login')!.onsubmit = async e => {
    e.preventDefault()
    if (!u.value.trim()) { u.setAttribute('aria-invalid', 'true'); u.focus(); err.textContent = 'Enter your username'; err.hidden = false; return }
    if (!p.value) { p.setAttribute('aria-invalid', 'true'); p.focus(); err.textContent = 'Enter your password'; err.hidden = false; return }
    go.disabled = true; go.textContent = 'Signing in…'
    try {
      await invoke('login', { username: u.value, password: p.value, remember: (document.getElementById('lrem') as HTMLInputElement).checked })
    } catch (x) {
      err.textContent = String(x); err.hidden = false
      go.disabled = false; go.textContent = 'Sign in'
      p.select(); p.focus()
    }
  }
  document.getElementById('lsrvsave')!.onclick = async () => {
    const api = (document.getElementById('lsrv') as HTMLInputElement).value.trim()
    try { await invoke('save_settings', { settings: { ...S.settings, api } }); toast('Server saved') } catch (x) { toast(String(x), true) }
  }
}

function passwordDialog() {
  const root = document.createElement('div')
  root.className = 'scrim'
  root.innerHTML = `<form class="modal" role="dialog" aria-modal="true" aria-labelledby="pt" novalidate>
    <p class="eyebrow">Account</p><h2 id="pt">Change password</h2>
    <p class="muted" style="margin:0 0 24px;font-size:14px">You stay signed in here. Every other device is signed out.</p>
    <label class="lbl" for="pc">Current password</label><input id="pc" type="password" autocomplete="current-password">
    <label class="lbl" for="pn">New password</label><input id="pn" type="password" autocomplete="new-password"><p class="muted" style="font-size:12px;margin:-10px 0 16px">At least 8 characters.</p>
    <label class="lbl" for="pr">Repeat new password</label><input id="pr" type="password" autocomplete="new-password">
    <div class="err" id="perr" role="alert" hidden style="margin:0 0 16px"></div>
    <div class="row" style="justify-content:flex-end"><button type="button" class="btn ghost" id="pno">Cancel</button><button class="btn go" id="pyes" style="min-width:0">Change password</button></div>
  </form>`
  document.body.append(root)
  const v = (id: string) => (root.querySelector('#' + id) as HTMLInputElement).value
  const err = root.querySelector('#perr') as HTMLElement
  const close = () => root.remove()
  ;(root.querySelector('#pc') as HTMLElement).focus()
  root.onkeydown = e => { if (e.key === 'Escape') close() }
  root.onmousedown = e => { if (e.target === root) close() }
  ;(root.querySelector('#pno') as HTMLElement).onclick = close
  ;(root.querySelector('form') as HTMLFormElement).onsubmit = async e => {
    e.preventDefault()
    const fail = (m: string) => { err.textContent = m; err.hidden = false }
    if (v('pn').length < 8) return fail('The new password needs at least 8 characters')
    if (v('pn') !== v('pr')) return fail('The new passwords don’t match')
    const btn = root.querySelector('#pyes') as HTMLButtonElement; btn.disabled = true
    try { await invoke('change_password', { current: v('pc'), new: v('pn') }); close(); toast('Password changed. Other devices were signed out.') }
    catch (x) { fail(String(x)); btn.disabled = false }
  }
}

// ---------------------------------------------------------------- actions
view.addEventListener('click', async e => {
  const el = (e.target as HTMLElement).closest<HTMLElement>('[data-act]')
  if (!el) return
  const { act, slug = '' } = el.dataset
  if (act === 'menu') { e.preventDefault(); e.stopPropagation(); openMenu(el, slug || currentSlug()!); return }
  if (el.hasAttribute('disabled')) return
  e.preventDefault()
  const s = slug || currentSlug() || ''
  switch (act) {
    case 'install': return installDialog(s)
    case 'play': return call('launch', { slug: s, option: el.dataset.opt != null ? Number(el.dataset.opt) : null })
    case 'update': case 'resume': return call('enqueue', { slug: s, kind: 'update' })
    case 'verify': { await call('enqueue', { slug: s, kind: 'verify' }); toast('Checking files…'); return }
    case 'pause': return call('stop', { slug: s, mode: 'pause' })
    case 'cancel': if (confirm('Cancel and delete what was downloaded so far?')) return call('stop', { slug: s, mode: 'cancel' }); return
    case 'folder': return call('open_dir', { slug: s })
    case 'uninstall': if (confirm(`Uninstall ${S.installs[s]?.title}? The game files will be deleted.`)) { await call('uninstall', { slug: s }); toast('Uninstalled') } return
    case 'refresh': return call('refresh')
    case 'feat': featPaused = true; return showSlide(Number(el.dataset.i))
    case 'feat-pause': featPaused = !featPaused; el.innerHTML = icon(featPaused ? 'play' : 'pause'); el.setAttribute('aria-label', featPaused ? 'Play slideshow' : 'Pause slideshow'); return
    case 'genre': genre = el.dataset.g ?? ''; return render()
    case 'libf': libFilter = el.dataset.f as typeof libFilter; return render()
    case 'gal': galIdx[s] = Number(el.dataset.i); return render()
    case 'lightbox': return lightbox(s, Number(el.dataset.i))
    case 'vid-sound': {
      const v = view.querySelector<HTMLVideoElement>('video.vid'); if (!v) return
      v.muted = !v.muted; if (!v.muted && v.paused) v.play().catch(() => {})
      el.innerHTML = icon(v.muted ? 'muted' : 'sound'); el.setAttribute('aria-pressed', String(!v.muted)); el.setAttribute('aria-label', v.muted ? 'Turn sound on' : 'Turn sound off')
      return
    }
    case 'vid-pause': {
      const v = view.querySelector<HTMLVideoElement>('video.vid'); if (!v) return
      if (v.paused) { v.dataset.userPaused = ''; v.play().catch(() => {}) } else { v.dataset.userPaused = '1'; v.pause() }
      el.innerHTML = icon(v.paused ? 'play' : 'pause'); el.setAttribute('aria-label', v.paused ? 'Play trailer' : 'Pause trailer')
      return
    }
    case 'chpw': return passwordDialog()
    case 'check-upd': {
      try {
        const ready = await invoke<boolean>('check_launcher_update')
        toast(ready ? 'An update is ready — use Restart to update' : 'You have the latest launcher')
      } catch (x) { toast(String(x), true) }
      return
    }
    case 'logout': {
      const busy = S.current || S.queue.length
      if (!confirm(busy ? 'Sign out? Downloads pause until you sign in again.' : `Sign out of ${BRAND.name}?`)) return
      await call('logout'); location.hash = '#/'; return
    }
    case 'browse-lib': { const p = await pickFolder({ directory: true }); if (typeof p === 'string') (document.getElementById('lib') as HTMLInputElement).value = p; return }
    case 'save-settings': {
      const v = (id: string) => document.getElementById(id) as HTMLInputElement
      const settings: Settings = { library: v('lib').value.trim(), speed_limit_kbps: S.settings.speed_limit_kbps, connections: Number(v('con').value), close_on_launch: v('col').checked, auto_update: v('au').checked, gpu_ui: v('gpu').checked, api: v('api').value.trim() }
      try { await invoke('save_settings', { settings }); toast('Saved') } catch (err) { toast(String(err), true) }
      return
    }
  }
})
view.addEventListener('contextmenu', e => {
  const card = (e.target as HTMLElement).closest<HTMLElement>('.gc')
  e.preventDefault()
  document.querySelector('.menu-list')?.remove()
  const slug = card?.dataset.slug
  if (!slug || !S.installs[slug]) return
  const list = document.createElement('div')
  list.className = 'menu-list ctx'; list.setAttribute('role', 'menu'); list.innerHTML = menuItems(slug, true)
  list.style.left = Math.min(e.clientX, innerWidth - 230) + 'px'
  list.style.top = Math.min(e.clientY, innerHeight - 220) + 'px'
  view.append(list)
  ;(list.querySelector('button:not([disabled])') as HTMLElement)?.focus()
  list.onkeydown = k => { if (k.key === 'Escape') list.remove() }
  setTimeout(() => document.addEventListener('click', () => list.remove(), { once: true }))
})
view.addEventListener('input', e => { const t = e.target as HTMLInputElement; if (t.id === 'con') document.getElementById('conv')!.textContent = t.value })
view.addEventListener('change', e => {
  const t = e.target as HTMLSelectElement
  if (!t.classList.contains('lim')) return
  if (t.value === 'custom') { customLimit(); return }
  call('set_speed_limit', { kbps: Number(t.value) }).then(() => toast(Number(t.value) ? `Downloads limited to ${limitLabel(Number(t.value))}` : 'No download limit'))
})
// the featured carousel: stops while the pointer or focus is on it, and with reduced motion
view.addEventListener('mouseover', e => { if ((e.target as HTMLElement).closest('.feat')) featHover = true })
view.addEventListener('mouseout', e => { if (!(e.relatedTarget as HTMLElement | null)?.closest?.('.feat')) featHover = false })
let featHover = false
function showSlide(i: number) {
  const n = S.catalog.games.length
  if (!n) return
  featIdx = ((i % n) + n) % n
  view.querySelectorAll<HTMLElement>('.feat .slide').forEach((el, j) => {
    const on = j === featIdx
    el.classList.toggle('on', on); el.setAttribute('aria-hidden', String(!on)); el.toggleAttribute('inert', !on)
  })
  view.querySelectorAll<HTMLElement>('.feat .pip').forEach((el, j) => { el.classList.toggle('on', j === featIdx); el.setAttribute('aria-current', String(j === featIdx)) })
}
setInterval(() => {
  const feat = view.querySelector('.feat')
  if (!feat || featPaused || featHover || reduceMotion() || document.hidden || feat.contains(document.activeElement) || S.catalog.games.length < 2) return
  showSlide(featIdx + 1)
}, 8000)

// ---------------------------------------------------------------- render
function currentSlug() { const m = location.hash.match(/^#\/game\/([^/]+)/); return m ? decodeURIComponent(m[1]) : null }
let lastRoute = ''
let loginShown = false
function render() {
  if (!S) return
  document.body.classList.toggle('signed-out', !S.account)
  if (!S.account) {
    if (loginShown && document.getElementById('login')) {
      // keep what the player typed; only refresh the notice
      const n = document.getElementById('lnote')!
      n.hidden = !S.auth_notice; n.querySelector('span')!.textContent = S.auth_notice ?? ''
      renderUpdate()
      return
    }
    view.innerHTML = vLogin(); bindLogin(); loginShown = true; lastRoute = ''
    document.getElementById('nav')!.innerHTML = ''
    document.getElementById('dock')!.innerHTML = ''
    document.getElementById('offline')!.hidden = true
    renderUpdate()
    return
  }
  loginShown = false
  const h = location.hash || '#/'
  const route = h.split('/')[1] || ''
  const keepScroll = h === lastRoute
  const y = view.scrollTop
  // never re-render settings under the user's cursor (would discard edits)
  if (route === 'settings' && keepScroll) return renderChrome()
  // a trailer that is playing keeps playing when the page is redrawn
  const keep = new Map([...view.querySelectorAll<HTMLVideoElement>('video[data-keep]')].map(v => [v.dataset.keep!, v]))
  view.innerHTML = route === 'game' ? vGame(currentSlug()!) : route === 'library' ? vLibrary() : route === 'downloads' ? vDownloads() : route === 'settings' ? vSettings() : vStore()
  view.querySelectorAll<HTMLVideoElement>('video[data-keep]').forEach(v => { const old = keep.get(v.dataset.keep!); if (old) v.replaceWith(old) })
  watchVideos()
  if (keepScroll) view.scrollTop = y
  lastRoute = h
  renderChrome()
}
/** Launcher self-update: title-bar button, and a blocking screen for required updates. */
function renderUpdate() {
  const u = S.launcher?.update
  const btn = document.getElementById('upd') as HTMLButtonElement
  btn.hidden = !(u && u.state === 'ready' && !u.required)
  if (!btn.hidden) { btn.innerHTML = `${icon('refresh')}Restart to update`; btn.title = `${BRAND.name} ${u!.version} is ready${u!.notes ? ' — ' + u!.notes : ''}` }
  const f = document.getElementById('force')!
  f.hidden = !(u && u.required && u.state !== 'error')
  if (!f.hidden) f.innerHTML = `<div class="force-in"><div class="force-mark">${SYMBOL}</div><p class="eyebrow">Required update</p><h1>Updating<br>${esc(BRAND.name)}</h1>
    <p class="muted">Version ${esc(u!.version)} ${u!.state === 'downloading' ? 'is downloading' : 'is installing'}. The launcher restarts by itself in a moment.</p>
    ${S.running.length ? '<p class="warn">Close your game to finish the update.</p>' : ''}<div class="force-bar"><i></i></div></div>`
}
document.getElementById('upd')!.onclick = async () => {
  const busy = S.current || S.queue.length
  if (busy && !confirm('Restart now? Your download pauses and continues after the update.')) return
  try { await invoke('install_launcher_update') } catch (e) { toast(String(e), true) }
}

function renderChrome() {
  renderUpdate()
  const route = (location.hash || '#/').split('/')[1] || ''
  const n = S.queue.length + (S.current ? 1 : 0)
  const link = (href: string, key: string, label: string, extra = '') => `<a href="${href}" class="${route === key || (key === '' && route === 'game') ? 'on' : ''}" ${route === key ? 'aria-current="page"' : ''}>${label}${extra}</a>`
  document.getElementById('nav')!.innerHTML = link('#/', '', 'Store') + link('#/library', 'library', 'Library') + link('#/downloads', 'downloads', 'Downloads', n ? `<span class="count">${n}</span>` : '')
  document.getElementById('offline')!.hidden = S.online
  const dock = document.getElementById('dock')!
  const showDock = S.current && route !== 'downloads' && !document.querySelector(`[data-live="btn"][data-slug="${S.current.slug}"]`)
  dock.innerHTML = showDock ? `<a class="dock" href="#/downloads"><div class="row"><b>${esc(S.catalog.games.find(g => g.slug === S.current!.slug)?.title ?? S.current!.slug)}</b><span class="num muted" data-live="dockpct">${Math.floor(pct(P) * 100)}%</span></div><div class="bar"><i data-live="bar" style="--p:${pct(P)}"></i></div></a>` : ''
}

/** Banner trailers only play while on screen and while the launcher is visible. */
const vidObs = new IntersectionObserver(es => es.forEach(e => {
  const v = e.target as HTMLVideoElement
  if (e.isIntersecting && !document.hidden && !v.dataset.userPaused) v.play().catch(() => {})
  else v.pause()
}), { threshold: 0.25 })
// playing the trailer in the gallery pauses the banner copy of it
view.addEventListener('play', e => {
  const t = e.target
  if (t instanceof HTMLVideoElement && !t.classList.contains('vid')) view.querySelectorAll<HTMLVideoElement>('video.vid').forEach(v => { v.dataset.userPaused = '1'; v.pause() })
}, true)
function watchVideos() { view.querySelectorAll<HTMLVideoElement>('video.vid').forEach(v => vidObs.observe(v)) }
document.addEventListener('visibilitychange', () => view.querySelectorAll<HTMLVideoElement>('video.vid').forEach(v => {
  if (document.hidden) v.pause()
  else if (!v.dataset.userPaused) v.play().catch(() => {})
}))

/** Cheap progress update: touch only live elements, no re-render. */
function paint() {
  if (!P) return
  const v = pct(P)
  document.querySelectorAll<HTMLElement>('[data-live="bar"],[data-live="mini"],[data-live="btn"]').forEach(el => el.style.setProperty('--p', String(v)))
  const set = (k: string, t: string) => document.querySelectorAll<HTMLElement>(`[data-live="${k}"]`).forEach(el => (el.textContent = t))
  set('pct', `${Math.floor(v * 100)}%`)
  set('dockpct', `${Math.floor(v * 100)}%`)
  set('cardpct', `${Math.floor(v * 100)}%`)
  document.querySelectorAll<SVGElement>('[data-live="spark"]').forEach(el => (el.innerHTML = spark()))
  set('speed', P.phase === 'verifying' ? '—' : `${bytes(P.speed)}/s`)
  set('eta', P.phase === 'downloading' ? eta(P.eta) : '—')
  set('amount', `${bytes(P.dl_done)} / ${bytes(P.dl_total)}`)
  set('phase', phaseLabel(P))
  document.querySelectorAll<HTMLElement>('[data-live="btnlabel"]').forEach(el => (el.innerHTML = activeLabel(v)))
}

// ---------------------------------------------------------------- boot
const win = getCurrentWindow()
document.getElementById('w-min')!.onclick = () => win.minimize()
document.getElementById('w-max')!.onclick = () => win.toggleMaximize()
document.getElementById('w-close')!.onclick = () => win.close()
document.getElementById('w-set')!.onclick = () => { if (S?.account) location.hash = '#/settings' }
document.querySelector('.tb-brand')!.addEventListener('dblclick', () => win.toggleMaximize())
window.addEventListener('hashchange', () => { view.scrollTop = 0; render() })

listen<Snap>('state', e => {
  const prevCurrent = S?.current?.slug
  S = e.payload
  if (!S.current || S.current.slug !== prevCurrent) P = null
  render()
})
listen<Prog>('progress', e => {
  const phaseChanged = P?.phase !== e.payload.phase || P?.part !== e.payload.part
  if (P?.slug !== e.payload.slug || phaseChanged) speedHist.length = 0
  P = e.payload
  if (P.phase === 'downloading') { speedHist.push(P.speed); if (speedHist.length > 300) speedHist.splice(0, speedHist.length - 300) }
  phaseChanged ? render() : paint()
})
listen<string>('notice', e => toast(e.payload))

;(async () => {
  S = await invoke<Snap>('state')
  render()
})()
