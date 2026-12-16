<script>
  import { CATEGORIES } from "./constants.js";
  import { fmtNumber } from "./format.js";

  let { series, bucketSeconds, onBucket } = $props();

  const HEIGHT = 190;
  const ML = 40;
  const MR = 8;
  const MT = 8;
  const MB = 22;

  let width = $state(720);
  let hoverIdx = $state(null);
  let kbIdx = $state(null);
  let focused = $state(false);

  let n = $derived(series.length);
  let innerW = $derived(Math.max(40, width - ML - MR));
  let innerH = HEIGHT - MT - MB;
  let slot = $derived(n > 0 ? innerW / n : innerW);
  let barW = $derived(Math.max(2, Math.min(40, slot * 0.72)));

  function total(bucket) {
    return CATEGORIES.reduce((sum, c) => sum + (bucket[c.value] || 0), 0);
  }

  let maxVal = $derived.by(() => {
    let max = 0;
    for (const b of series) max = Math.max(max, total(b), b.failed || 0);
    if (max <= 4) return Math.max(1, max);
    const pow = Math.pow(10, Math.floor(Math.log10(max)));
    const step = [1, 2, 5, 10].map((m) => m * pow).find((s) => max / s <= 4) || pow * 10;
    return Math.ceil(max / step) * step;
  });

  let yTicks = $derived.by(() => {
    if (maxVal <= 4) return Array.from({ length: maxVal + 1 }, (_, i) => i);
    return [0, 1, 2, 3, 4].map((i) => (maxVal * i) / 4);
  });

  function y(value) {
    return MT + innerH - (value / maxVal) * innerH;
  }
  function cx(i) {
    return ML + slot * i + slot / 2;
  }

  let bars = $derived(
    series.map((b, i) => {
      let acc = 0;
      const segs = [];
      for (const c of CATEGORIES) {
        const v = b[c.value] || 0;
        if (v <= 0) continue;
        const top = y(acc + v);
        const bottom = y(acc);
        segs.push({ key: c.value, y: top, h: Math.max(1, bottom - top) });
        acc += v;
      }
      return { i, x: cx(i) - barW / 2, segs };
    })
  );

  let failedPoints = $derived(series.map((b, i) => cx(i) + "," + y(b.failed || 0)).join(" "));

  function pad(v) {
    return String(v).padStart(2, "0");
  }
  function tickLabel(t) {
    const d = new Date(t);
    if (Number.isNaN(d.getTime())) return "";
    const md = pad(d.getUTCMonth() + 1) + "-" + pad(d.getUTCDate());
    const hm = pad(d.getUTCHours()) + ":" + pad(d.getUTCMinutes());
    if (bucketSeconds >= 86400) return md;
    if (n * bucketSeconds > 2 * 86400) return md + " " + pad(d.getUTCHours()) + "h";
    return hm;
  }
  function fullLabel(t) {
    const d = new Date(t);
    if (Number.isNaN(d.getTime())) return String(t);
    const end = new Date(d.getTime() + bucketSeconds * 1000);
    const day = d.getUTCFullYear() + "-" + pad(d.getUTCMonth() + 1) + "-" + pad(d.getUTCDate());
    const hm = (x) => pad(x.getUTCHours()) + ":" + pad(x.getUTCMinutes());
    if (bucketSeconds >= 86400) return day;
    return day + " " + hm(d) + "–" + hm(end) + " UTC";
  }

  let tickStep = $derived(Math.max(1, Math.ceil((n * 64) / innerW)));
  let ticks = $derived(
    series.map((b, i) => ({ i, label: tickLabel(b.t) })).filter((t) => t.i % tickStep === 0)
  );

  let activeIdx = $derived(hoverIdx ?? (focused ? kbIdx : null));
  let active = $derived(activeIdx !== null ? series[activeIdx] : null);

  function summary(b) {
    return (
      fullLabel(b.t) +
      ": " +
      fmtNumber(total(b)) +
      " events, " +
      fmtNumber(b.failed || 0) +
      " failed (" +
      CATEGORIES.map((c) => c.value + " " + (b[c.value] || 0)).join(", ") +
      ")"
    );
  }

  let tipLeft = $derived.by(() => {
    if (activeIdx === null) return 0;
    const half = 100;
    return Math.min(Math.max(cx(activeIdx), half + 4), width - half - 4);
  });

  function onKeydown(event) {
    if (n === 0) return;
    let next = kbIdx ?? 0;
    if (event.key === "ArrowRight") next = Math.min(n - 1, next + 1);
    else if (event.key === "ArrowLeft") next = Math.max(0, next - 1);
    else if (event.key === "Home") next = 0;
    else if (event.key === "End") next = n - 1;
    else if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      event.stopPropagation();
      onBucket(series[next]);
      return;
    } else return;
    event.preventDefault();
    kbIdx = next;
    hoverIdx = null;
  }
</script>

<div class="chart" bind:clientWidth={width}>
  <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
  <svg
    {width}
    height={HEIGHT}
    role="group"
    tabindex="0"
    aria-label="Activity by time bucket. Use left and right arrow keys to move between buckets and Enter to open the audit log for that bucket."
    onkeydown={onKeydown}
    onfocus={() => {
      focused = true;
      if (kbIdx === null) kbIdx = Math.max(0, n - 1);
    }}
    onblur={() => (focused = false)}
  >
    {#each yTicks as tick (tick)}
      <line class="grid" x1={ML} x2={width - MR} y1={y(tick)} y2={y(tick)} />
      <text class="axis" x={ML - 6} y={y(tick) + 3} text-anchor="end">{fmtNumber(Math.round(tick))}</text>
    {/each}

    {#if active}
      <rect class="hl" x={ML + slot * activeIdx} y={MT} width={slot} height={innerH} />
    {/if}

    {#each bars as bar (bar.i)}
      {#each bar.segs as seg (seg.key)}
        <rect class={"seg seg-" + seg.key} x={bar.x} y={seg.y} width={barW} height={seg.h} />
      {/each}
    {/each}

    <polyline class="failed-line" points={failedPoints} />
    {#each series as b, i (i)}
      {#if b.failed > 0}
        <path
          class="failed-mark"
          d={"M" + cx(i) + " " + (y(b.failed) - 4) + " l4 4 l-4 4 l-4 -4 z"}
        />
      {/if}
    {/each}

    {#each ticks as tick (tick.i)}
      <text class="axis" x={cx(tick.i)} y={HEIGHT - 6} text-anchor="middle">{tick.label}</text>
    {/each}

    {#each series as b, i (i)}
      <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
      <rect
        class="hit"
        x={ML + slot * i}
        y={MT}
        width={slot}
        height={innerH + MB}
        onpointerenter={() => (hoverIdx = i)}
        onpointerleave={() => (hoverIdx = null)}
        onclick={() => onBucket(b)}
      />
    {/each}
  </svg>

  {#if active}
    <div class="tip" style={"left:" + tipLeft + "px"} aria-hidden="true">
      <div class="tip-head">{fullLabel(active.t)}</div>
      <div class="tip-row"><span>total</span><b>{fmtNumber(total(active))}</b></div>
      {#each CATEGORIES as c (c.value)}
        <div class={"tip-row cat-" + c.value}>
          <span class="cat-tag">{c.label}</span><b>{fmtNumber(active[c.value] || 0)}</b>
        </div>
      {/each}
      <div class="tip-row tip-failed"><span>✕ failed</span><b>{fmtNumber(active.failed || 0)}</b></div>
    </div>
  {/if}

  <div class="sr-only" role="status">{focused && active ? summary(active) : ""}</div>

  <ul class="legend" aria-label="Legend">
    {#each CATEGORIES as c (c.value)}
      <li class={"cat-" + c.value}><span class="cat-tag">{c.label}</span></li>
    {/each}
    <li class="legend-failed"><svg width="18" height="10" aria-hidden="true"><path d="M0 5 H18" class="failed-line" /><path d="M9 1 l4 4 l-4 4 l-4 -4 z" class="failed-mark" /></svg> failed</li>
  </ul>
</div>

<style>
  .chart {
    position: relative;
    min-width: 0;
  }
  svg {
    display: block;
    max-width: 100%;
    border-radius: 3px;
  }
  svg:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  .grid {
    stroke: var(--line);
    stroke-width: 1;
  }
  .axis {
    fill: var(--faint);
    font-size: 10px;
    font-family: var(--mono);
  }
  .hl {
    fill: var(--sel-bg);
  }
  .hit {
    fill: transparent;
    cursor: pointer;
  }
  .seg-login {
    fill: var(--login);
  }
  .seg-ddl {
    fill: var(--ddl);
  }
  .seg-dml {
    fill: var(--dml);
  }
  .seg-permission {
    fill: var(--permission);
  }
  .seg-admin {
    fill: var(--admin);
  }
  .failed-line {
    fill: none;
    stroke: var(--fail);
    stroke-width: 1.5;
    stroke-dasharray: 4 3;
  }
  .failed-mark {
    fill: var(--bg);
    stroke: var(--fail);
    stroke-width: 1.5;
  }
  .tip {
    position: absolute;
    top: 6px;
    transform: translateX(-50%);
    min-width: 170px;
    padding: 6px 8px;
    border: 1px solid var(--line-2);
    border-radius: 4px;
    background: var(--bg-3);
    font-size: 11px;
    pointer-events: none;
    z-index: 3;
    box-shadow: 0 4px 14px rgba(0, 0, 0, 0.5);
  }
  .tip-head {
    color: var(--muted);
    margin-bottom: 3px;
    white-space: nowrap;
  }
  .tip-row {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    font-variant-numeric: tabular-nums;
  }
  .tip-row b {
    color: var(--text);
    font-weight: 500;
  }
  .tip-failed {
    margin-top: 2px;
    padding-top: 2px;
    border-top: 1px solid var(--line);
    color: var(--fail);
  }
  .legend {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 14px;
    margin: 6px 0 0 40px;
    padding: 0;
    list-style: none;
    font-size: 10.5px;
    color: var(--muted);
  }
  .legend-failed {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    color: var(--fail);
  }
</style>
