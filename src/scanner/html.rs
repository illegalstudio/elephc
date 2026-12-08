//! Purpose:
//! The self-contained HTML projection of the scan report: one page, no external assets,
//! the same payload the `--json` sidecar writes, rendered with the monitor/call-graph
//! page chrome — app bar with the brand hairline, icon view switcher, overflow menu with
//! theme and keyboard shortcuts, sidebar list, legend and a verdict bar.
//!
//! Called from:
//! - `crate::scanner::finish` when `--html` names an output file.
//!
//! Key details:
//! - The data is embedded as one JSON script block with every `<` escaped, so a PHP
//!   string in a finding message can never close the script element.
//! - Views hide what does not match: a view (tier), a picked file, or the search box
//!   hides non-matching panels and rows, and an empty result shows one quiet card.
//! - Written only when asked: the template lives in the scanner binary, not in every
//!   compiled program.

use super::Outcome;

/// Renders the self-contained HTML report page for one scan outcome.
pub(crate) fn html_bytes(outcome: &Outcome) -> std::io::Result<Vec<u8>> {
    let data = serde_json::to_string(&super::report::report_json(outcome))?;
    // `<` escape keeps a `</script>` inside a PHP identifier harmless in the payload.
    let data = data.replace('<', "\\u003c");
    let title = outcome.entry.replace('&', "&amp;").replace('<', "&lt;");
    Ok(render_page(crate::brand::mark_data_uri(), &title, &data).into_bytes())
}

/// Writes the self-contained HTML report for one scan outcome through the safe artifact
/// writer (`O_EXCL` staging and atomic rename, never following a planted symlink).
#[cfg(test)]
pub(crate) fn write_html(outcome: &Outcome, path: &str) -> std::io::Result<()> {
    let bytes = html_bytes(outcome)?;
    crate::pipeline::artifact_io::write_artifact(std::path::Path::new(path), &bytes)
}

/// Expands the template placeholders in one pass. A substituted value is never
/// rescanned, so an entry path containing `__SCAN_DATA__` stays a title and a payload
/// containing `__TITLE__` stays data.
fn render_page(logo: &str, title: &str, data: &str) -> String {
    let template = if crate::terminal_style::is_ascii() {
        TEMPLATE
            .replace('—', "-")
            .replace('…', "...")
            .replace('▸', ">")
            .replace('·', "*")
    } else {
        TEMPLATE.to_string()
    };
    let mut out = String::with_capacity(template.len() + data.len());
    let mut rest = template.as_str();
    loop {
        let mut next: Option<(usize, &str, &str)> = None;
        for (key, value) in [
            ("__LOGO__", logo),
            ("__TITLE__", title),
            ("__SCAN_DATA__", data),
        ] {
            if let Some(position) = rest.find(key) {
                if next.is_none_or(|(best, _, _)| position < best) {
                    next = Some((position, key, value));
                }
            }
        }
        let Some((position, key, value)) = next else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..position]);
        out.push_str(value);
        rest = &rest[position + key.len()..];
    }
    out
}

/// The page template: styles and script are inline, data arrives in `__SCAN_DATA__`.
const TEMPLATE: &str = r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Scan __TITLE__ — elephc scan report</title>
<style>
:root {
  --bg: #faf9f7; --panel: #ffffff; --ink: #1c1b1a; --muted: #5f5a54;
  --line: #e5e2de; --edge: #a8a29b; --border: #e7e3de; --accent: #d6005e;
  --on-accent: #ffffff; --accent-container: #ffe3ee; --on-accent-container: #5c0026;
  --pass: #1b6d3a; --pass-container: #c8f2d2; --on-pass-container: #00210c;
  --fail: #ba1a1a; --fail-container: #ffdad6; --on-fail-container: #410002;
  --brand: linear-gradient(90deg, #ff0070 0%, #ff5252 38%, #ff8f2c 68%, #ffb800 100%);
  --sidebar-w: 18rem; --sel: rgba(214,0,94,.08); --hover: rgba(28,27,26,.05);
  --nav-h: 3rem;
}
@media (prefers-color-scheme: dark) {
  :root:not([data-theme="light"]) {
    --bg: #151413; --panel: #1f1e1c; --ink: #ece9e5; --muted: #b9b3ab;
    --line: #3a3733; --edge: #6e6862; --border: #33302c; --accent: #ff5c99;
    --on-accent: #3e0018; --accent-container: #5a1530; --on-accent-container: #ffd9e5;
    --pass: #8bd69b; --pass-container: #00522a; --on-pass-container: #c8f2d2;
    --fail: #ffb4ab; --fail-container: #93000a; --on-fail-container: #ffdad6;
    --sel: rgba(255,92,153,.16); --hover: rgba(255,255,255,.06);
  }
}
:root[data-theme="dark"] {
  --bg: #151413; --panel: #1f1e1c; --ink: #ece9e5; --muted: #b9b3ab;
  --line: #3a3733; --edge: #6e6862; --border: #33302c; --accent: #ff5c99;
  --on-accent: #3e0018; --accent-container: #5a1530; --on-accent-container: #ffd9e5;
  --pass: #8bd69b; --pass-container: #00522a; --on-pass-container: #c8f2d2;
  --fail: #ffb4ab; --fail-container: #93000a; --on-fail-container: #ffdad6;
  --sel: rgba(255,92,153,.16); --hover: rgba(255,255,255,.06);
}
* { box-sizing: border-box; }
html, body { margin: 0; height: 100%; background: var(--bg); color: var(--ink);
  font-family: Roboto, system-ui, -apple-system, Segoe UI, sans-serif; }
/* -- App bar: fixed height, logo tile on white, one brand hairline under it. -- */
header { position: relative; display: flex; gap: .75rem; align-items: center; padding: 0 1rem 2px;
  height: 3.1rem; flex-wrap: nowrap; overflow: hidden; background: var(--panel); }
header::after { content: ""; position: absolute; left: 0; right: 0; bottom: 0; height: 2px; background: var(--brand); }
header > * { flex: none; }
header .logo { flex: none; display: block; padding: 4px; box-sizing: content-box; background: #ffffff;
  border: 1px solid var(--border); border-radius: 10px; }
header h1 { font-size: 1.05rem; margin: 0; font-weight: 500; flex: 0 1 auto; min-width: 3rem;
  white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
header .meta { color: var(--muted); font-size: .82rem; white-space: nowrap;
  flex: 0 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; }
header .spacer { flex: 1 1 auto; min-width: .25rem; }
header input { padding: .35rem .6rem; border: 1px solid var(--border); border-radius: 999px;
  background: var(--bg); color: var(--ink); font-size: .85rem; width: 13rem; }
/* Outlined icons (the page's ICONS): 24 grid, 2px stroke, the text colour. */
.ic { display: block; width: 18px; height: 18px; fill: none; stroke: currentColor; stroke-width: 2;
  stroke-linecap: round; stroke-linejoin: round; flex: none; }
#menubtn, #startover { display: grid; place-items: center; width: 34px; height: 34px; padding: 0; }
#startover[data-idle] { color: var(--muted); }
#startover:not([data-idle]):hover { border-color: var(--accent); }
.htool { padding: .26rem .55rem; border: 1px solid var(--border); border-radius: 999px;
  background: var(--bg); color: var(--ink); font-size: .78rem; cursor: pointer; }
.htool.on { background: var(--accent); color: var(--on-accent); border-color: var(--accent); }
/* -- View switcher: one segmented control, icons + labels. -- */
#viewbar { display: inline-flex; align-items: center; gap: 2px; padding: 2px;
  background: var(--bg); border: 1px solid var(--border); border-radius: 999px; }
#viewbar button { border: 0; background: transparent; color: var(--muted); cursor: pointer;
  padding: .26rem .55rem; border-radius: 999px; font-size: .78rem; display: inline-flex;
  align-items: center; gap: .3rem; white-space: nowrap; }
#viewbar button .g { display: grid; place-items: center; }
#viewbar button .g .ic { width: 15px; height: 15px; }
#viewbar button.on { background: var(--accent-container); color: var(--on-accent-container); font-weight: 600; }
#viewbar button:hover:not(.on) { background: var(--hover); color: var(--ink); }
@media (max-width: 1000px) {
  #viewbar button span:not(.g) { display: none; }
  #viewbar button.on span:not(.g) { display: inline; }
  #viewbar button { padding: .26rem .4rem; }
}
@media (max-width: 880px) { header .meta { display: none; } header input { width: 8rem; } }
/* -- Sidebar: files, severity dot, stacked path. -- */
#sidebar { position: absolute; top: 3.1rem; left: 0; bottom: var(--nav-h); width: var(--sidebar-w);
  display: flex; flex-direction: column; background: var(--panel); border-right: 1px solid var(--line); }
.side-head { display: flex; align-items: baseline; justify-content: space-between; gap: .5rem;
  padding: .6rem .85rem; border-bottom: 1px solid var(--border); }
.side-head .t { font-size: .92rem; font-weight: 500; color: var(--ink); }
.side-head .sort { margin-left: auto; font-size: .7rem; color: var(--muted); text-transform: uppercase;
  letter-spacing: .05em; font-variant-numeric: tabular-nums; }
#fnlist { list-style: none; margin: 0; padding: .3rem; overflow-y: auto; flex: 1; }
.fnrow { display: grid; grid-template-columns: 8px 1fr auto; gap: .65rem; align-items: center;
  padding: .45rem .6rem; border-radius: 12px; cursor: pointer; border: 1px solid transparent;
  background: transparent; color: var(--ink); font: inherit; width: 100%; text-align: left; }
.fnrow:hover { background: var(--hover); }
.fnrow.sel { background: var(--sel); }
.fnrow .sw { width: 8px; height: 8px; border-radius: 50%; background: var(--pass); flex: none; }
.fnrow .sw.blocking { background: var(--fail); }
.fnrow .sw.unscannable { background: var(--edge); }
.fnrow .sw.stub { background: #d6005e; }
.fnrow .nm { min-width: 0; display: flex; flex-direction: column; }
.fnrow .nm .n { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; font-size: .85rem; line-height: 1.25; }
.fnrow .val { display: flex; flex-direction: column; align-items: flex-end; }
.fnrow .val .pv { font-size: .8rem; font-weight: 650; color: var(--muted); font-variant-numeric: tabular-nums; }
/* -- Findings panels. -- */
#scan { position: absolute; top: 3.1rem; left: var(--sidebar-w); right: 0; bottom: var(--nav-h);
  overflow: auto; padding: 1rem 1.25rem 2rem; background: var(--bg); }
.phead { display: flex; flex-wrap: wrap; align-items: center; gap: .5rem .6rem; margin: 0 0 .75rem; max-width: 1100px; }
.phead .pt { font-size: 1rem; font-weight: 500; color: var(--ink); }
.phead .pnote { font-size: .78rem; color: var(--muted); }
.phead .pchip { display: inline-flex; align-items: center; gap: .3rem; height: 1.6rem; padding: 0 .65rem;
  border: 1px solid var(--border); border-radius: 8px; font-size: .76rem; color: var(--muted); background: var(--panel); }
.phead .pchip b { color: var(--ink); font-weight: 600; }
.phead .pchip.fail { border-color: transparent; background: var(--fail-container); color: var(--on-fail-container); }
.phead .pchip.accent { border-color: transparent; background: var(--accent-container); color: var(--on-accent-container); }
.phead .pchip.pass { border-color: transparent; background: var(--pass-container); color: var(--on-pass-container); }
.pcard { background: var(--panel); border: 1px solid var(--border); border-radius: 16px; overflow: hidden;
  max-width: 1100px; margin: 0 0 1.4rem; }
.pcard.pempty { padding: 1rem 1.25rem; color: var(--muted); font-size: .85rem; }
#empty { color: var(--muted); font-size: .78rem; padding: 1rem .85rem; }
table { border-collapse: collapse; width: 100%; }
th { text-align: left; font-size: .75rem; color: var(--muted); font-weight: 500;
  padding: .65rem 1rem; border-bottom: 1px solid var(--border); white-space: nowrap; }
td { padding: .6rem 1rem; border-bottom: 1px solid var(--border); vertical-align: middle; font-size: .85rem; }
tbody tr:last-child td { border-bottom: 0; }
td.site { font-variant-numeric: tabular-nums; white-space: nowrap; color: var(--muted); max-width: 20rem;
  overflow: hidden; }
td.site code { font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: .8rem;
  display: inline-flex; align-items: baseline; max-width: 20rem; min-width: 0; overflow: hidden; }
td.site .dir { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; direction: rtl; }
td.site .base { flex: none; color: var(--ink); }
td.site .sitefile { border: 0; background: transparent; color: var(--ink); font: inherit;
  font-weight: 600; cursor: pointer; padding: 0; }
td.site .sitefile:hover { color: var(--accent); text-decoration: underline; }
td.site .siteline { color: var(--muted); font-weight: 400; }
td.site .pathband { margin-top: .3rem; font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  font-size: .72rem; font-weight: 400; color: var(--muted); background: var(--bg);
  border: 1px solid var(--border); border-radius: 6px; padding: .2rem .45rem;
  white-space: normal; word-break: break-all; max-width: 20rem; }
td.site .pathband[hidden] { display: none; }
td.sym code { display: inline-block; padding: .14rem .5rem; border-radius: 8px;
  background: var(--bg); border: 1px solid var(--border); white-space: nowrap;
  max-width: 26ch; overflow: hidden; text-overflow: ellipsis; vertical-align: middle;
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: .8rem; }
td.msg { color: var(--muted); }
tr.row:hover { background: var(--hover); cursor: pointer; }
tr.detail { display: none; }
tr.detail.open { display: table-row; }
tr.detail td { background: var(--bg); border-top: 0; padding: .6rem 1rem .9rem 2.4rem; }
tr.detail .dsrc code { display: block; white-space: pre; overflow: auto; font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  font-size: .8rem; color: var(--ink); background: var(--panel); border: 1px solid var(--border);
  border-radius: 8px; padding: .5rem .75rem; margin-bottom: .5rem; }
tr.detail .dhelp { font-size: .8rem; color: var(--muted); }
tr.detail .dhelp b { color: var(--ink); font-weight: 600; }
/* A command in prose sits in a gray chip so it cannot be read as part of the
   sentence: same recipe on the help line and the verdict bar. */
.cmd, #nav .cmd { font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: .78rem;
  background: var(--line); border: 1px solid var(--border); border-radius: 5px;
  padding: .04rem .35rem; color: var(--ink); }
.chev { display: inline-block; width: 1.1rem; color: var(--muted); font-size: .75rem; }
tr.open-row .chev { transform: rotate(90deg); }
.flagchip, .pkgchip { display: inline-flex; align-items: center; height: 1.5rem; padding: 0 .55rem;
  border-radius: 999px; font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  font-size: .72rem; font-weight: 600; margin-right: .3rem; }
.flagchip { background: var(--accent-container); color: var(--on-accent-container); }
.pkgchip { border: 1px dashed var(--edge); color: var(--muted); }
.tagchip { display: inline-flex; align-items: center; height: 1.5rem; padding: 0 .55rem;
  border-radius: 999px; background: var(--bg); border: 1px solid var(--border);
  color: var(--muted); font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  font-size: .72rem; font-weight: 600; }
/* -- Overflow menu (views, theme, help). -- */
#menu { position: fixed; z-index: 25; background: var(--panel); border: 1px solid var(--border);
  border-radius: 11px; padding: .4rem; min-width: 19rem; max-width: min(23rem, 94vw);
  box-shadow: 0 14px 44px rgba(20,14,10,.26); }
#menu[hidden] { display: none; }
#menu .mfirst { border-bottom: 1px solid var(--border); border-radius: 7px 7px 0 0; margin-bottom: .1rem; }
#menu .mh { font-size: .66rem; text-transform: uppercase; letter-spacing: .07em;
  color: var(--muted); font-weight: 700; padding: .5rem .55rem .25rem; }
#menu .mrow { display: flex; align-items: center; gap: .6rem; width: 100%; text-align: left;
  background: transparent; border: 0; border-radius: 7px; padding: .42rem .55rem;
  color: var(--ink); font: inherit; font-size: .85rem; cursor: pointer; }
#menu button.mrow:hover, #menu label.mrow:hover { background: var(--hover); }
#menu .mrow.mstatic { cursor: default; }
#menu .mrow.mstatic:hover { background: transparent; }
#menu .mrow.on { background: var(--sel); }
#menu .mi { width: 1.15rem; text-align: center; flex: none; color: var(--muted); }
#menu .mrow.on .mi { color: var(--accent); }
#menu .mi .ic { width: 18px; height: 18px; margin: 0 auto; }
#menu .ml { flex: 1; min-width: 0; display: flex; flex-direction: column; line-height: 1.25; }
#menu .ml em { font-style: normal; font-size: .73rem; color: var(--muted); margin-top: .05rem; }
#menu kbd { font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: .7rem;
  background: var(--bg); border: 1px solid var(--border); border-radius: 4px;
  padding: .04rem .3rem; color: var(--muted); flex: none; }
#menu .mseg { display: inline-flex; gap: 2px; padding: 2px; background: var(--bg);
  border: 1px solid var(--border); border-radius: 7px; flex: none; }
#menu .mseg button { border: 0; background: transparent; color: var(--muted); cursor: pointer;
  border-radius: 5px; padding: .16rem .42rem; font-size: .76rem; }
#menu .mseg button.on { background: var(--accent-container); color: var(--on-accent-container); }
/* -- Keyboard help dialog. -- */
#help { position: fixed; inset: 0; z-index: 20; background: rgba(20,14,10,.45);
  display: flex; align-items: center; justify-content: center; }
#help[hidden] { display: none; }
#help .card { background: var(--panel); border: 1px solid var(--border); border-radius: 12px;
  padding: 1rem 1.2rem; min-width: 20rem; max-width: 90vw; max-height: 80vh; overflow: auto;
  box-shadow: 0 12px 40px rgba(20,14,10,.28); }
#help .hh { font-size: .78rem; text-transform: uppercase; letter-spacing: .06em;
  color: var(--muted); margin-bottom: .6rem; }
#help dl { display: grid; grid-template-columns: auto 1fr; gap: .38rem .9rem; margin: 0; }
#help dt { font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: .78rem;
  background: var(--bg); border: 1px solid var(--border); border-radius: 5px;
  padding: .05rem .4rem; justify-self: start; color: var(--ink); }
#help dd { margin: 0; font-size: .84rem; color: var(--ink); }
#help .hf { margin-top: .9rem; font-size: .74rem; color: var(--muted); }
/* -- Legend and verdict bar. -- */
.legend { position: fixed; right: .8rem; bottom: calc(var(--nav-h) + .4rem); font-size: .74rem;
  color: var(--muted); background: var(--panel); border: 1px solid var(--border);
  border-radius: 12px; padding: .4rem .6rem; max-width: 22rem; z-index: 4; }
#nav { position: absolute; left: 0; right: 0; bottom: 0; height: var(--nav-h); display: flex; gap: .55rem;
  align-items: center; padding: .45rem .8rem; background: var(--panel); border-top: 1px solid var(--border);
  z-index: 5; }
#nav .label { font-size: .76rem; color: var(--muted); font-variant-numeric: tabular-nums; white-space: nowrap; }
#nav code { font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: .78rem;
  color: var(--ink); background: var(--bg); border: 1px solid var(--border); border-radius: 6px;
  padding: .15rem .5rem; max-width: 46%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
#nav .spacer { flex: 1 1 auto; }
#nav .count { border: 1px solid var(--border); border-radius: 999px; padding: .18rem .55rem;
  font-size: .76rem; color: var(--muted); white-space: nowrap; }
#nav .count b { color: var(--ink); font-weight: 600; }
#nav .exit { border: 1px solid transparent; border-radius: 999px; padding: .18rem .6rem;
  font-size: .76rem; font-weight: 600; white-space: nowrap; }
#nav .exit.fail { background: var(--fail-container); color: var(--on-fail-container); }
#nav .exit.pass { background: var(--pass-container); color: var(--on-pass-container); }
</style>
</head>
<body>
<header>
  <img class="logo" src="__LOGO__" alt="" width="20" height="21">
  <h1 id="title"></h1>
  <span class="meta" id="meta"></span>
  <span class="spacer"></span>
  <div id="viewbar"></div>
  <button id="startover" class="htool" aria-label="Start over" title="Start over — all findings, no file, no search (r)"><svg class="ic" viewBox="0 0 24 24" aria-hidden="true"><path d="M4 12a8 8 0 1 0 2.4-5.7M4 4v4h4"/></svg></button>
  <input id="search" type="search" placeholder="Find a finding…" autocomplete="off">
  <button id="menubtn" class="htool" aria-label="Menu" aria-expanded="false" title="Views, appearance and shortcuts"><svg class="ic" viewBox="0 0 24 24" aria-hidden="true"><path d="M4 7h16M4 12h16M4 17h16"/></svg></button>
</header>
<aside id="sidebar">
  <div class="side-head"><span class="t">Files</span><span class="sort" id="sortlabel"></span></div>
  <ul id="fnlist"></ul>
</aside>
<main id="scan"><div id="sections"></div></main>
<div id="menu" hidden>
  <button id="resetbtn" class="mrow mfirst"><span class="mi"><svg class="ic" viewBox="0 0 24 24" aria-hidden="true"><path d="M4 12a8 8 0 1 0 2.4-5.7M4 4v4h4"/></svg></span><span class="ml">Start over<em>All findings, no file, no search</em></span><kbd>r</kbd></button>
  <div class="mh">Views</div>
  <button class="mrow" data-tier=""><span class="mi"><svg class="ic" viewBox="0 0 24 24" aria-hidden="true"><rect x="4" y="4" width="7" height="7" rx="1.5"/><rect x="13" y="4" width="7" height="7" rx="1.5"/><rect x="4" y="13" width="7" height="7" rx="1.5"/><rect x="13" y="13" width="7" height="7" rx="1.5"/></svg></span><span class="ml">All findings<em>Every tier, grouped by severity</em></span><kbd>a</kbd></button>
  <button class="mrow" data-tier="package"><span class="mi"><svg class="ic" viewBox="0 0 24 24" aria-hidden="true"><path d="M3 8l9-5 9 5-9 5zM3 8v8l9 5 9-5V8"/><path d="M12 13v8"/></svg></span><span class="ml">Requires packages<em>Declare the managed native package</em></span><kbd>p</kbd></button>
  <button class="mrow" data-tier="blocking"><span class="mi"><svg class="ic" viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="9"/><path d="M9 9l6 6M15 9l-6 6"/></svg></span><span class="ml">Compile blockers<em>A full build is proven to fail here</em></span><kbd>b</kbd></button>
  <button class="mrow" data-tier="unscannable"><span class="mi"><svg class="ic" viewBox="0 0 24 24" aria-hidden="true"><path d="M2 12s3.5-6 10-6 10 6 10 6-3.5 6-10 6S2 12 2 12z"/><path d="M4 4l16 16"/></svg></span><span class="ml">Unscannable<em>Withheld or possibly incomplete</em></span><kbd>u</kbd></button>
  <button class="mrow" data-tier="stub"><span class="mi"><svg class="ic" viewBox="0 0 24 24" aria-hidden="true"><path d="M12 3l9.5 17h-19z"/><path d="M12 10v4M12 17h.01"/></svg></span><span class="ml">Runtime stubs<em>Compiles, throws when reached</em></span><kbd>s</kbd></button>
  <div class="mh">Appearance</div>
  <div class="mrow mstatic"><span class="mi"><svg class="ic" viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="8"/><path d="M12 4a8 8 0 0 1 0 16z" fill="currentColor"/></svg></span><span class="ml">Theme</span>
    <span class="mseg" id="themeseg"></span>
  </div>
  <div class="mh">Help</div>
  <button id="helpbtn" class="mrow"><span class="mi"><svg class="ic" viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="9"/><path d="M9.5 9.5a2.5 2.5 0 1 1 3.5 2.3c-.7.3-1 .9-1 1.7M12 17h.01"/></svg></span><span class="ml">Keyboard shortcuts</span><kbd>?</kbd></button>
</div>
<div id="help" hidden role="dialog" aria-modal="true" aria-labelledby="helptitle"><div class="card">
  <div class="hh" id="helptitle">Keyboard</div>
  <dl>
    <dt>a</dt><dd>All findings</dd>
    <dt>b</dt><dd>Compile blockers</dd>
    <dt>u</dt><dd>Unscannable files</dd>
    <dt>s</dt><dd>Runtime stubs</dd>
    <dt>p</dt><dd>Requires packages</dd>
    <dt>/</dt><dd>Focus the search box</dd>
    <dt>r</dt><dd>Start over (all views, no file, no search)</dd>
    <dt>?</dt><dd>This dialog</dd>
    <dt>Esc</dt><dd>Close this dialog, or clear the active filters</dd>
  </dl>
  <div class="hf">Esc or ? to close</div>
</div></div>
<div class="legend" id="legend">Scan runs the analysis path; code generation is not checked. Build remains the verdict.</div>
<div id="nav">
  <span class="label" id="compilelabel"></span>
  <code id="compile"></code>
  <span class="label" id="declarelabel" hidden>Declare first:</span>
  <code id="declare" hidden></code>
  <span class="spacer"></span>
  <span class="count" id="c-blockers"><b>0</b> blockers</span>
  <span class="count" id="c-unscannable"><b>0</b> unscannable</span>
  <span class="count" id="c-stubs"><b>0</b> stubs</span>
  <span class="count" id="c-packages"><b>0</b> packages</span>
  <span class="exit" id="exit"></span>
</div>
<script>
'use strict';
const DATA = __SCAN_DATA__;
const $ = s => document.querySelector(s);
const esc = s => String(s).replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;').replace(/"/g,'&quot;');
// Outlined icons (24 grid, 2px stroke, currentColor), as on the monitor pages.
const ICONS = {
  all: '<rect x="4" y="4" width="7" height="7" rx="1.5"/><rect x="13" y="4" width="7" height="7" rx="1.5"/><rect x="4" y="13" width="7" height="7" rx="1.5"/><rect x="13" y="13" width="7" height="7" rx="1.5"/>',
  blocking: '<circle cx="12" cy="12" r="9"/><path d="M9 9l6 6M15 9l-6 6"/>',
  unscannable: '<path d="M2 12s3.5-6 10-6 10 6 10 6-3.5 6-10 6S2 12 2 12z"/><path d="M4 4l16 16"/>',
  stub: '<path d="M12 3l9.5 17h-19z"/><path d="M12 10v4M12 17h.01"/>',
  package: '<path d="M3 8l9-5 9 5-9 5zM3 8v8l9 5 9-5V8"/><path d="M12 13v8"/>',
};
const icon = name => '<svg class="ic" viewBox="0 0 24 24" aria-hidden="true">' + ICONS[name] + '</svg>';
const TIERS = [
  { key: 'package', title: 'Requires packages', head: 'pass', icon: 'package',
    blurb: 'declare the managed package to build', kind: 'sites' },
  { key: 'blocking', title: 'Compile blockers', head: 'fail', icon: 'blocking',
    blurb: 'a full build is proven to fail here', kind: 'sites' },
  { key: 'unscannable', title: 'Unscannable', head: '', icon: 'unscannable',
    blurb: 'analysis withheld or possibly incomplete behind a broken file', kind: 'sites' },
  { key: 'stub', title: 'Compiles, throws at run time', head: 'accent', icon: 'stub',
    blurb: 'these call sites compile and throw when reached', kind: 'sites' },
];
const TIER_BY_KEY = new Map(TIERS.map(t => [t.key, t]));
function pathParts(p) {
  const i = p.lastIndexOf('/');
  return i < 0 ? ['', p] : [p.slice(0, i + 1), p.slice(i + 1)];
}
function pathHtml(p) {
  const [dir, base] = pathParts(p);
  return `<span class="dir"><bdi>${esc(dir)}</bdi></span><span class="base">${esc(base)}</span>`;
}
function siteCell(path, line, title) {
  return `<code class="sitecode" title="${esc(title)}"><button class="sitefile" data-path="${esc(path)}">${esc(pathParts(path)[1])}</button>${line ? `<span class="siteline">${esc(line)}</span>` : ''}</code>
    <div class="pathband" hidden>${esc(path)}</div>`;
}
function siteLabelCell(label) {
  // A source-file label (the entry program, a withheld file) follows the same
  // basename-first rule, whether the scan ran with an absolute or a relative
  // path; a short tag like `autoload` stays plain text.
  return label === 'autoload' ? esc(label) : siteCell(label, '', label);
}
// The help line names a command in one of three fixed templates: a quoted
// `elephc native add …` with an optional parenthesised flag note, a bare
// `elephc build …` tail, or a bare flag. Each run becomes one gray chip.
function highlightHelp(text) {
  const html = esc(text);
  if (/'[^']*elephc [^']*'/.test(html)) {
    const quoted = html.replace(/'([^']*elephc [^']*)'/g, (m, command) =>
      `<code class="cmd">${command}</code>`);
    return quoted.replace(/(\(--[^)]*\))/, m =>
      '(' + m.slice(1, -1).replace(/(--[a-z-]+)/g, '<code class="cmd">$1</code>') + ')');
  }
  const token = /elephc (?:native add|build)/;
  let out = '';
  let pos = 0;
  while (pos < html.length) {
    const match = token.exec(html.slice(pos));
    if (!match) { out += html.slice(pos); break; }
    const start = pos + match.index;
    out += html.slice(pos, start);
    let i = start;
    let quote = '';
    while (i < html.length) {
      const ch = html[i];
      if (quote) {
        if (ch === quote) quote = '';
      } else if (ch === "'" || ch === '"') {
        quote = ch;
      } else if (html.startsWith(' (--', i)) {
        break;
      } else if (html.startsWith(' and ', i) && token.test(html.slice(i + 5))) {
        break;
      }
      i++;
    }
    out += '<code class="cmd">' + html.slice(start, i) + '</code>';
    pos = i;
  }
  return out.replace(/(\(--[^)]*\))/, m =>
    '(' + m.slice(1, -1).replace(/(--[a-z-]+)/g, '<code class="cmd">$1</code>') + ')');
}
function plural(n, one, many) { return `${n} ${n === 1 ? one : many}`; }
// The withheld diagnostic names the failing include by absolute path; the Site
// cell already names that file, so print its basename and keep the full
// message on the cell tooltip.
function messageHtml(f) {
  if (f.tier !== 'unscannable') return esc(f.message);
  const short = f.message.replace(
    /(analysis withheld, because )(\S+)( failed to (?:parse|load))/,
    (m, pre, path, post) => pre + pathParts(path)[1] + post
  );
  return short === f.message ? esc(f.message)
    : `<span title="${esc(f.message)}">${esc(short)}</span>`;
}
function fileOf(f) {
  if (f.site && f.site.file) return f.site.file;
  if (f.tier === 'unscannable') return f.symbol;
  if (f.label && f.label !== 'autoload') return f.label;
  return null;
}
const worstOrder = ['clean', 'package', 'stub', 'unscannable', 'blocking'];
function worst(a, b) { return worstOrder.indexOf(b) > worstOrder.indexOf(a) ? b : a; }

// -- View switcher: All + one segment per tier, icons and labels. --
function renderViewbar(active) {
  $('#viewbar').innerHTML = [{ key: '', label: 'All', icon: 'all' }]
    .concat(TIERS.map(t => ({ key: t.key, label: shortLabel(t), icon: t.icon })))
    .map(v => `<button data-tier="${v.key}" aria-pressed="${active === v.key}" class="${active === v.key ? 'on' : ''}">
      <span class="g">${icon(v.icon)}</span><span>${esc(v.label)}</span></button>`).join('');
}
function shortLabel(t) {
  return { blocking: 'Blockers', unscannable: 'Unscannable', stub: 'Stubs', package: 'Packages' }[t.key];
}

// -- Sidebar list: severity-sorted files with stacked paths. --
function renderFiles(filter) {
  const byFile = Object.create(null);
  for (const f of DATA.findings) {
    const file = fileOf(f);
    if (!file) continue;
    byFile[file] = byFile[file] || { n: 0, status: 'clean' };
    byFile[file].n += 1;
    byFile[file].status = worst(byFile[file].status, f.tier);
  }
  if (!byFile[DATA.entry]) byFile[DATA.entry] = { n: 0, status: 'clean' };
  const files = Object.keys(byFile).sort((a, b) =>
    worstOrder.indexOf(byFile[b].status) - worstOrder.indexOf(byFile[a].status) || a.localeCompare(b));
  $('#sortlabel').textContent = `${plural(files.length, 'file', 'files')} · by severity`;
  $('#fnlist').innerHTML = files.map(file => {
    const info = byFile[file];
    const [_, base] = pathParts(file);
    return `<li><button class="fnrow ${filter.file === file ? 'sel' : ''}" data-file="${esc(file)}" title="${esc(file)}" aria-label="${esc(base)} (${info.status})">
      <span class="sw ${info.status}" aria-hidden="true"></span>
      <span class="nm"><span class="n">${esc(base)}</span></span>
      <span class="val"><span class="pv">${info.n || ''}</span></span></button></li>`;
  }).join('');
}

// -- Sections: active view only, or every non-empty tier. --
function renderSections(filter) {
  const q = filter.q.toLowerCase();
  const filtered = !!filter.tier || !!filter.file || !!q;
  const views = filter.tier ? [TIER_BY_KEY.get(filter.tier)].filter(Boolean) : TIERS;
  const parts = [];
  for (const tier of views) {
    const rows = DATA.findings.filter(f => f.tier === tier.key)
      .filter(f => !filter.file || fileOf(f) === filter.file)
      .filter(f => !q || (f.symbol + ' ' + f.message).toLowerCase().includes(q));
    if (!rows.length) continue;
    const unit = tier.kind === 'files' ? ['file', 'files'] : ['site', 'sites'];
    const headChip = `<span class="pchip ${tier.head}"><b>${rows.length}</b> ${rows.length === 1 ? unit[0] : unit[1]}</span>`;
    const body = rows.length ? `<table><thead><tr><th></th><th>Site</th><th>Symbol</th><th>Message</th><th>Remediation</th></tr></thead><tbody>` +
      rows.map(f => {
        const site = f.site ? siteCell(f.site.file, `:${f.site.line}:${f.site.col}`, `${f.site.file}:${f.site.line}:${f.site.col}`)
          : siteLabelCell(f.label || fileOf(f) || '');
        const chips = (f.remediation.flags || []).map(flag => `<span class="flagchip">${esc(flag)}</span>`).join('') +
          (f.remediation.packages || []).map(pkg => `<span class="pkgchip">native:${esc(pkg)}</span>`).join('');
        const detail = [];
        if (f.source) detail.push(`<div class="dsrc"><code>${esc(f.source)}</code></div>`);
        if (f.help) detail.push(`<div class="dhelp"><b>help:</b> ${highlightHelp(f.help)}</div>`);
        const hasDetail = detail.length > 0;
        return `<tr class="${hasDetail ? 'row' : ''}"><td style="width:2.4rem">${hasDetail ? '<span class="chev">▸</span>' : ''}</td>
          <td class="site">${site}</td>
          <td class="sym">${f.tier === 'unscannable'
            ? `<span class="tagchip" title="${esc(f.symbol)}">blocked</span>`
            : `<code title="${esc(f.symbol)}">${esc(f.symbol)}</code>`}</td>
          <td class="msg">${messageHtml(f)}</td>
          <td>${chips}</td></tr>` +
          (hasDetail ? `<tr class="detail"><td colspan="5">${detail.join('')}</td></tr>` : '');
      }).join('') + '</tbody></table>'
      : `<div class="pempty">No findings in ${esc(tier.title.toLowerCase())} for ${esc(filter.file || 'these files')}.</div>`;
    parts.push(`<section><div class="phead"><span class="pt">${tier.title}</span>
      <span class="pnote">${tier.blurb}</span>${headChip}</div>
      <div class="pcard">${body}</div></section>`);
  }
  $('#sections').innerHTML = parts.length ? parts.join('')
    : `<div class="pcard pempty" style="max-width:1100px">No findings match the current filter — clear the view, the file or the search box.</div>`;
  function toggleRow(tr) {
    const next = tr.nextElementSibling;
    if (!next || !next.classList.contains('detail')) return;
    const open = next.classList.toggle('open');
    tr.classList.toggle('open-row', open);
    tr.setAttribute('aria-expanded', open ? 'true' : 'false');
  }
  document.querySelectorAll('tr.row').forEach(tr => {
    tr.setAttribute('tabindex', '0');
    tr.setAttribute('role', 'button');
    tr.setAttribute('aria-expanded', 'false');
    tr.addEventListener('click', ev => {
      if (ev.target.closest('.sitefile, .pathband')) return;
      toggleRow(tr);
    });
    tr.addEventListener('keydown', ev => {
      if (ev.key === 'Enter' || ev.key === ' ') {
        ev.preventDefault();
        toggleRow(tr);
      }
    });
  });
  document.querySelectorAll('.sitefile').forEach(btn => btn.addEventListener('click', ev => {
    ev.stopPropagation();
    const band = btn.closest('td').querySelector('.pathband');
    if (band) band.hidden = !band.hidden;
  }));
}

// -- Hash deep links: #tier=…&file=… with literal '/' separators. --
function readHash() {
  const get = k => {
    const m = location.hash.slice(1).match(new RegExp('(?:^|&)' + k + '=([^&]*)'));
    if (!m) return '';
    try { return decodeURIComponent(m[1]); } catch (e) { return ''; }
  };
  return { tier: get('tier'), file: get('file') };
}
function writeHash(params) {
  const merged = Object.assign(readHash(), params);
  const items = [];
  for (const [k, v] of Object.entries(merged)) if (v) items.push(k + '=' + encodeURIComponent(v).replace(/%2F/g, '/'));
  history.replaceState(null, '', items.length ? '#' + items.join('&') : '#');
}
function rerender() {
  const filter = readHash();
  filter.q = $('#search').value;
  renderViewbar(filter.tier);
  renderFiles(filter);
  renderSections(filter);
  $('#startover').toggleAttribute('data-idle', !(filter.tier || filter.file || filter.q));
  document.querySelectorAll('#menu [data-tier]').forEach(b =>
    b.classList.toggle('on', (b.dataset.tier || '') === filter.tier));
}

// -- Theme: system / light / dark, remembered per site. --
const THEME_KEY = 'elephc-scan:theme';
const THEMES = [
  { key: 'system', label: 'Auto' },
  { key: 'light', label: 'Light' },
  { key: 'dark', label: 'Dark' },
];
let themeIdx = 0;
const themeEls = THEMES.map((t, i) => {
  const b = document.createElement('button');
  b.textContent = t.label;
  b.addEventListener('click', () => { themeIdx = i; applyTheme(); });
  $('#themeseg').appendChild(b);
  return b;
});
function applyTheme() {
  const t = THEMES[themeIdx];
  if (t.key === 'system') document.documentElement.removeAttribute('data-theme');
  else document.documentElement.setAttribute('data-theme', t.key);
  themeEls.forEach((b, i) => b.classList.toggle('on', i === themeIdx));
  try { localStorage.setItem(THEME_KEY, t.key); } catch (e) {}
}
try {
  const saved = localStorage.getItem(THEME_KEY);
  themeIdx = Math.max(0, THEMES.findIndex(t => t.key === saved));
} catch (e) {}
applyTheme();

// -- Overflow menu and keyboard help. --
const menu = $('#menu'), menubtn = $('#menubtn'), help = $('#help');
function menuOpen() { return !menu.hasAttribute('hidden'); }
function setMenu(on) {
  menu.toggleAttribute('hidden', !on);
  menubtn.classList.toggle('on', on);
  menubtn.setAttribute('aria-expanded', on ? 'true' : 'false');
  if (!on) return;
  const r = menubtn.getBoundingClientRect(), m = menu.getBoundingClientRect();
  menu.style.left = Math.max(6, Math.min(r.right - m.width, window.innerWidth - m.width - 6)) + 'px';
  menu.style.top = (r.bottom + 6) + 'px';
}
function setHelp(on) { help.toggleAttribute('hidden', !on); }
menubtn.addEventListener('click', ev => { ev.stopPropagation(); setMenu(!menuOpen()); });
document.addEventListener('click', ev => {
  if (!ev.target.closest('#menu, #menubtn')) setMenu(false);
});
menu.addEventListener('click', ev => {
  const tier = ev.target.closest('[data-tier]');
  if (tier) { writeHash({ tier: tier.dataset.tier }); rerender(); setMenu(false); return; }
  if (ev.target.closest('#helpbtn')) { setMenu(false); setHelp(true); }
  if (ev.target.closest('#resetbtn')) { resetFilters(); setMenu(false); }
});
help.addEventListener('click', ev => { if (ev.target === help) setHelp(false); });
$('#viewbar').addEventListener('click', ev => {
  const b = ev.target.closest('button[data-tier]');
  if (!b) return;
  writeHash({ tier: b.dataset.tier === readHash().tier ? '' : b.dataset.tier });
  rerender();
});
$('#fnlist').addEventListener('click', ev => {
  const b = ev.target.closest('button[data-file]');
  if (!b) return;
  writeHash({ file: b.dataset.file === readHash().file ? '' : b.dataset.file });
  rerender();
});
$('#search').addEventListener('input', rerender);
function resetFilters() {
  writeHash({ tier: '', file: '' });
  $('#search').value = '';
  rerender();
}
$('#startover').addEventListener('click', resetFilters);
document.addEventListener('keydown', ev => {
  if (ev.target.matches('input, textarea, select')) {
    if (ev.key === 'Escape') { $('#search').value = ''; rerender(); $('#search').blur(); }
    return;
  }
  const keys = { a: '', b: 'blocking', u: 'unscannable', s: 'stub', p: 'package' };
  if (ev.key in keys) { writeHash({ tier: keys[ev.key] }); rerender(); }
  else if (ev.key === '/') { ev.preventDefault(); $('#search').focus(); }
  else if (ev.key === 'r') resetFilters();
  else if (ev.key === '?') setHelp(help.hasAttribute('hidden'));
  else if (ev.key === 'Escape') {
    if (!help.hasAttribute('hidden')) setHelp(false);
    else if (menuOpen()) setMenu(false);
    else resetFilters();
  }
});

// -- Chrome and verdict bar. --
$('#title').textContent = 'scan ' + pathParts(DATA.entry)[1];
$('#title').title = DATA.entry;
const totalWord = DATA.files.total === 1 ? 'file' : 'files';
const autoloaded = DATA.files.autoloaded ? ` · ${DATA.files.autoloaded} autoloaded` : '';
$('#meta').textContent = `PHP ${DATA.profile.php} · ${DATA.profile.target} · strict_php ${DATA.profile.strict_php ? 'on' : 'off'} · ${DATA.files.scanned}/${DATA.files.total} ${totalWord} scanned${autoloaded}`;
const flags = [...new Set(DATA.findings.flatMap(f => f.remediation.flags || []))];
const packages = [...new Set(DATA.findings.flatMap(f => f.remediation.packages || []))];
const hasBlocking = DATA.findings.some(f => f.tier === 'blocking' || f.tier === 'unscannable');
function quoteArg(s) {
  return /^[A-Za-z0-9_.:\/@%+=,-]+$/.test(s) ? s : "'" + s.replace(/'/g, "'\\''") + "'";
}
const buildOptions = DATA.build_options || [];
const profileFlag = flags.find(f => f.startsWith('--php-version '));
const options = buildOptions.filter(o => !(profileFlag && o.startsWith('--php-version ')));
const allFlags = [...options, ...flags.filter(f => !options.includes(f))];
$('#compilelabel').textContent = hasBlocking ? 'Build after fixes:' : 'Build with:';
$('#compile').textContent = 'elephc build ' + quoteArg(DATA.entry) + (allFlags.length ? ' ' + allFlags.join(' ') : '');
$('#compile').title = 'elephc build ' + quoteArg(DATA.entry) + (allFlags.length ? ' ' + allFlags.join(' ') : '');
if (packages.length) {
  $('#declarelabel').hidden = false;
  $('#declare').hidden = false;
  const manifest = DATA.manifest_path ? ' --manifest-path ' + quoteArg(DATA.manifest_path) : '';
  const target = DATA.profile && DATA.profile.target ? ' --target ' + quoteArg(DATA.profile.target) : '';
  $('#declare').textContent = packages.map(pkg => 'elephc native add ' + pkg + manifest + target).join(' && ');
}
const count = (n, one, many) => `<b>${n}</b> ${n === 1 ? one : many}`;
$('#c-blockers').innerHTML = count(DATA.summary.blockers, 'blocker', 'blockers');
$('#c-unscannable').innerHTML = count(DATA.summary.unscannable, 'unscannable', 'unscannable');
$('#c-stubs').innerHTML = count(DATA.summary.stubs, 'stub', 'stubs');
$('#c-packages').innerHTML = count(DATA.summary.packages, 'package', 'packages');
const exit = $('#exit');
exit.textContent = `exit ${DATA.exit} (--fail-on=${DATA.fail_on})`;
exit.classList.add(DATA.exit === 2 ? 'fail' : 'pass');
rerender();
</script>
</body>
</html>
"##;
