use std::collections::HashMap;
use std::fmt::Write as _;

use crate::engines::hex;
use crate::report::Finding;

pub struct Summary<'a> {
    pub cases: u64,
    pub agree: u64,
    pub diverge: u64,
    pub invalid: u64,
    pub seconds: f64,
    pub seed: u64,
    pub stack_gaps: bool,
    pub cells: &'a [[u32; 3]],
    pub kinds: &'a HashMap<String, (u64, usize)>,
    pub outcomes: &'a HashMap<String, u64>,
    pub findings: &'a [Finding],
}

fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn counted(map: &HashMap<String, impl Copy + Into<u64>>, key: &str) -> String {
    let mut rows: Vec<(&String, u64)> = map.iter().map(|(k, v)| (k, (*v).into())).collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let items: Vec<String> = rows
        .iter()
        .map(|(name, count)| format!("{{\"name\":{},\"count\":{count}}}", quote(name)))
        .collect();
    format!("\"{key}\":[{}]", items.join(","))
}

fn data(summary: &Summary) -> String {
    let mut json = String::new();
    let _ = write!(
        json,
        "{{\"cases\":{},\"agree\":{},\"diverge\":{},\"invalid\":{},\"seconds\":{:.2},\"seed\":{},\"stackGaps\":{},",
        summary.cases,
        summary.agree,
        summary.diverge,
        summary.invalid,
        summary.seconds,
        summary.seed,
        summary.stack_gaps
    );
    let cells: Vec<String> = summary
        .cells
        .iter()
        .map(|c| format!("[{},{},{}]", c[0], c[1], c[2]))
        .collect();
    let _ = write!(json, "\"cells\":[{}],", cells.join(","));
    let kinds: HashMap<String, u64> = summary
        .kinds
        .iter()
        .map(|(k, (count, _))| (k.clone(), *count))
        .collect();
    let _ = write!(json, "{},", counted(&kinds, "kinds"));
    let _ = write!(json, "{},", counted(summary.outcomes, "outcomes"));
    let findings: Vec<String> = summary
        .findings
        .iter()
        .map(|finding| {
            let observed: Vec<String> = finding
                .observed
                .iter()
                .map(|entry| {
                    let logs: Vec<String> =
                        entry.outcome.logs.iter().map(|log| quote(log)).collect();
                    format!(
                        "{{\"engine\":{},\"status\":{},\"units\":{},\"logs\":[{}]}}",
                        quote(&entry.engine),
                        quote(&entry.outcome.status.label()),
                        entry.outcome.units,
                        logs.join(",")
                    )
                })
                .collect();
            let replay = format!(
                "quorum replay program.so --data {} --budget {}",
                hex(&finding.case.data),
                finding.case.budget
            );
            format!(
                "{{\"signature\":{},\"summary\":{},\"seed\":{},\"index\":{},\"before\":{},\"after\":{},\"asm\":{},\"replay\":{},\"observed\":[{}]}}",
                quote(&finding.signature),
                quote(&finding.summary),
                finding.seed,
                finding.index,
                finding.original_ops,
                finding.case.program.ops.len(),
                quote(&finding.case.program.to_string()),
                quote(&replay),
                observed.join(",")
            )
        })
        .collect();
    let _ = write!(json, "\"findings\":[{}]}}", findings.join(","));
    json
}

pub fn render(summary: &Summary) -> String {
    TEMPLATE.replace("__DATA__", &data(summary))
}

const TEMPLATE: &str = r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="color-scheme" content="dark">
<title>quorum</title>
<style>
:root {
  --bg: #0a0c0f;
  --panel: #111419;
  --line: #1d222a;
  --text: #e8eaed;
  --muted: #8a919c;
  --green: #3ddc97;
  --red: #ff5c6c;
  --amber: #f2b84b;
  --violet: #a78bfa;
  --mono: ui-monospace, "SF Mono", "JetBrains Mono", Menlo, Consolas, monospace;
  --sans: -apple-system, BlinkMacSystemFont, "Inter", "Segoe UI", system-ui, sans-serif;
}
* { box-sizing: border-box; }
html { background: var(--bg); color: var(--text); font-family: var(--sans); -webkit-text-size-adjust: 100%; }
body { margin: 0 auto; max-width: 1080px; padding: 56px 24px 96px; line-height: 1.5; }
header h1 { font-size: clamp(44px, 9vw, 84px); letter-spacing: -0.04em; margin: 0; font-weight: 700; line-height: 1; }
header p { color: var(--muted); font-size: clamp(16px, 2.4vw, 20px); margin: 14px 0 0; max-width: 640px; }
.meta { margin-top: 18px; font: 12px var(--mono); color: var(--muted); display: flex; flex-wrap: wrap; gap: 6px 18px; }
.stats { display: grid; grid-template-columns: repeat(auto-fit, minmax(200px, 1fr)); gap: 12px; margin: 44px 0 36px; }
.stat { background: var(--panel); border: 1px solid var(--line); border-radius: 14px; padding: 18px 20px; }
.stat b { display: block; font: 600 34px var(--mono); letter-spacing: -0.03em; }
.stat span { color: var(--muted); font-size: 13px; }
.stat.good b { color: var(--green); }
.stat.bad b { color: var(--red); }
h2 { font-size: 13px; text-transform: uppercase; letter-spacing: 0.14em; color: var(--muted); margin: 52px 0 16px; font-weight: 600; }
.wall { display: grid; grid-template-columns: repeat(50, 1fr); gap: 3px; background: var(--panel); border: 1px solid var(--line); border-radius: 14px; padding: 16px; }
.cell { aspect-ratio: 1; border-radius: 3px; background: var(--green); opacity: 0.85; }
.cell.rejected { background: var(--violet); }
.cell.empty { background: var(--line); opacity: 1; }
.legend { display: flex; gap: 18px; margin-top: 12px; font: 12px var(--mono); color: var(--muted); flex-wrap: wrap; }
.legend i { display: inline-block; width: 10px; height: 10px; border-radius: 2px; margin-right: 6px; vertical-align: -1px; }
#tip { position: fixed; pointer-events: none; background: #000; border: 1px solid var(--line); padding: 8px 10px; border-radius: 8px; font: 12px var(--mono); display: none; z-index: 5; white-space: nowrap; }
table { width: 100%; border-collapse: collapse; font: 13px var(--mono); }
td, th { padding: 10px 12px; border-bottom: 1px solid var(--line); text-align: left; vertical-align: middle; }
th { color: var(--muted); font-weight: 500; }
td.n { text-align: right; width: 110px; }
.bar { height: 4px; background: var(--red); border-radius: 2px; margin-top: 6px; opacity: 0.8; }
.card { background: var(--panel); border: 1px solid var(--line); border-radius: 16px; padding: 22px; margin-bottom: 18px; }
.card h3 { margin: 0 0 4px; font: 600 15px var(--mono); color: var(--red); }
.card p { margin: 0 0 16px; color: var(--muted); font-size: 14px; }
.cols { display: grid; grid-template-columns: minmax(0, 1fr); gap: 14px; }
@media (min-width: 860px) { .cols { grid-template-columns: minmax(0, 0.8fr) minmax(0, 1.6fr); } }
pre { margin: 0; font: 12.5px/1.55 var(--mono); background: #0b0e12; border: 1px solid var(--line); border-radius: 10px; padding: 12px 14px; overflow-x: auto; }
.engines { display: grid; grid-template-columns: repeat(auto-fit, minmax(190px, 1fr)); gap: 10px; }
.eng { border: 1px solid var(--line); border-radius: 10px; padding: 10px 12px; background: #0b0e12; min-width: 0; }
.eng.out { border-color: var(--red); }
.eng header { display: flex; justify-content: space-between; align-items: baseline; font: 12px var(--mono); color: var(--muted); margin-bottom: 6px; }
.eng header b { color: var(--text); font-size: 13px; }
.pill { font: 600 12px var(--mono); }
.pill.ok { color: var(--green); }
.pill.err { color: var(--amber); }
.logs { font: 11.5px/1.5 var(--mono); color: var(--muted); max-height: 140px; overflow: auto; overflow-wrap: anywhere; }
.logs div.diff { color: var(--red); }
.replay { margin-top: 14px; font: 12px var(--mono); color: var(--muted); display: flex; gap: 10px; align-items: center; flex-wrap: wrap; }
.replay code { background: #0b0e12; border: 1px solid var(--line); border-radius: 6px; padding: 4px 8px; overflow-wrap: anywhere; }
button { font: 12px var(--mono); color: var(--text); background: var(--line); border: 0; border-radius: 6px; padding: 5px 10px; cursor: pointer; }
.foot { color: var(--muted); font-size: 13px; margin-top: 56px; max-width: 760px; }
.foot code { font-family: var(--mono); font-size: 12px; }
</style>
</head>
<body>
<header>
  <h1>quorum</h1>
  <p>three sBPF virtual machines run the same program. when they disagree, one of them is wrong.</p>
  <div class="meta" id="meta"></div>
</header>
<section class="stats" id="stats"></section>
<h2>every cell is a batch of programs</h2>
<div class="wall" id="wall"></div>
<div class="legend" id="legend"></div>
<div id="tip"></div>
<h2>divergence kinds</h2>
<table id="kinds"></table>
<h2>minimized findings</h2>
<div id="findings"></div>
<p class="foot">
  engines: <code>lean</code> is leansol, the Lean 4 sBPF vm. <code>interp</code> and <code>jit</code> are the interpreter and x86 jit from Anza's <code>solana-sbpf</code> 0.28.0. every program is an ELF produced by one writer and verified by Anza's verifier before any engine sees it. programs log their registers and a memory digest, so state differences surface even when execution succeeds. the syscall surface is limited to <code>sol_log_64_</code> and <code>sol_log_compute_units_</code>, ordered like Agave's: the meter is charged before anything is logged. unit costs are modeled.
</p>
<script id="data" type="application/json">__DATA__</script>
<script>
const D = JSON.parse(document.getElementById("data").textContent);
const fmt = n => n.toLocaleString("en-US");
const el = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text !== undefined) e.textContent = text; return e; };

const meta = document.getElementById("meta");
[`seed ${D.seed}`, `${D.seconds.toFixed(1)}s`, `${fmt(Math.round(D.cases / Math.max(D.seconds, 0.001)))} programs/s`, `stack gaps ${D.stackGaps ? "on" : "off"}`].forEach(t => meta.append(el("span", "", t)));

const stats = document.getElementById("stats");
const pct = D.cases ? (100 * D.agree / D.cases).toFixed(2) : "0";
[["programs", fmt(D.cases), ""], ["agreed", `${pct}%`, "good"], ["diverged", fmt(D.diverge), D.diverge ? "bad" : "good"], ["rejected", fmt(D.invalid), ""]].forEach(([label, value, cls]) => {
  const s = el("div", "stat " + cls); s.append(el("b", "", value), el("span", "", label)); stats.append(s);
});

const shade = share => `hsl(${Math.round(150 * (1 - Math.min(1, share * 20)))} 72% 58%)`;
const legend = document.getElementById("legend");
const swatch = (color, label) => { const item = el("span"); const dot = el("i"); dot.style.background = color; item.append(dot, label); legend.append(item); };
swatch("var(--green)", "none diverged");
[1, 2, 3, 4].forEach(p => swatch(shade(p / 100), `${p}% of the batch`));
swatch(shade(0.05), "5% or more");
if (D.invalid) swatch("var(--violet)", "rejected by verifier");

const wall = document.getElementById("wall");
const tip = document.getElementById("tip");
const per = D.cases / D.cells.length;
D.cells.forEach(([a, r, d], i) => {
  const total = a + r + d;
  const c = el("div", "cell" + (total === 0 ? " empty" : d === 0 && r ? " rejected" : ""));
  if (d) {
    c.style.background = shade(d / total);
    if (d / total >= 0.025) c.style.boxShadow = "0 0 10px rgba(255, 92, 108, 0.55)";
  }
  c.addEventListener("mouseenter", () => {
    tip.textContent = `${fmt(Math.round(i * per))}–${fmt(Math.round((i + 1) * per) - 1)}  ·  ${fmt(a)} agree  ·  ${fmt(d)} diverge  ·  ${fmt(r)} rejected`;
    tip.style.display = "block";
  });
  c.addEventListener("mousemove", e => { tip.style.left = Math.min(e.clientX + 14, innerWidth - tip.offsetWidth - 8) + "px"; tip.style.top = e.clientY + 16 + "px"; });
  c.addEventListener("mouseleave", () => { tip.style.display = "none"; });
  wall.append(c);
});

const kinds = document.getElementById("kinds");
const head = el("tr"); ["kind", "programs"].forEach((t, i) => head.append(el("th", i ? "n" : "", t))); kinds.append(head);
if (!D.kinds.length) { const r = el("tr"); r.append(el("td", "", "none. every program produced identical outcomes on every engine.")); kinds.append(r); }
const peak = Math.max(1, ...D.kinds.map(k => k.count));
D.kinds.forEach(k => {
  const r = el("tr"); const name = el("td", "", k.name);
  const bar = el("div", "bar"); bar.style.width = (100 * k.count / peak) + "%"; name.append(bar);
  r.append(name, el("td", "n", fmt(k.count))); kinds.append(r);
});

const out = document.getElementById("findings");
if (!D.findings.length) out.append(el("p", "", "no findings to show."));
D.findings.forEach(f => {
  const card = el("div", "card");
  card.append(el("h3", "", f.signature), el("p", "", `${f.summary}. reduced from ${f.before} to ${f.after} instructions.`));
  const cols = el("div", "cols");
  cols.append(el("pre", "", f.asm));
  const groups = {};
  f.observed.forEach(o => { const k = JSON.stringify([o.status, o.units, o.logs]); (groups[k] = groups[k] || []).push(o); });
  const majority = Object.values(groups).sort((a, b) => b.length - a.length)[0][0];
  const engines = el("div", "engines");
  f.observed.forEach(o => {
    const same = JSON.stringify([o.status, o.units, o.logs]) === JSON.stringify([majority.status, majority.units, majority.logs]);
    const box = el("div", "eng" + (same ? "" : " out"));
    const h = el("header"); h.append(el("b", "", o.engine), el("span", "", `${fmt(o.units)} units`));
    const pill = el("div", "pill " + (o.status === "ok" ? "ok" : "err"), o.status);
    const logs = el("div", "logs");
    o.logs.forEach((line, i) => logs.append(el("div", line !== majority.logs[i] ? "diff" : "", line)));
    if (!o.logs.length) logs.append(el("div", "", "no log output"));
    box.append(h, pill, logs); engines.append(box);
  });
  cols.append(engines); card.append(cols);
  const replay = el("div", "replay"); const code = el("code", "", f.replay); const copy = el("button", "", "copy");
  copy.addEventListener("click", () => { navigator.clipboard.writeText(f.replay); copy.textContent = "copied"; setTimeout(() => copy.textContent = "copy", 1200); });
  replay.append(code, copy); card.append(replay); out.append(card);
});
</script>
</body>
</html>
"##;
