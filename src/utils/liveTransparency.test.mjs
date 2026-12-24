import test from "node:test";
import assert from "node:assert/strict";
import {
  DEFAULT_LIVE_TRANSPARENCY,
  applyLiveGlassVars,
  computeLiveGlassMetrics,
  computeLiveGlassVars,
  normalizeLiveTransparency,
  resetLiveTransparency,
} from "./liveTransparency.js";

test("default and reset transparency values equal 50%", () => {
  assert.equal(DEFAULT_LIVE_TRANSPARENCY, 50);
  assert.equal(resetLiveTransparency(), 50);
});

test("normalizeLiveTransparency clamps bounds and rejects invalid values", () => {
  assert.equal(normalizeLiveTransparency(0), 0);
  assert.equal(normalizeLiveTransparency(50), 50);
  assert.equal(normalizeLiveTransparency(100), 100);
  assert.equal(normalizeLiveTransparency(-20), 0);
  assert.equal(normalizeLiveTransparency(180), 100);
  assert.equal(normalizeLiveTransparency(42.6), 43);
  assert.equal(normalizeLiveTransparency("73"), 73);
  assert.equal(normalizeLiveTransparency(NaN), DEFAULT_LIVE_TRANSPARENCY);
  assert.equal(normalizeLiveTransparency(Infinity), DEFAULT_LIVE_TRANSPARENCY);
  assert.equal(normalizeLiveTransparency(null), DEFAULT_LIVE_TRANSPARENCY);
  assert.equal(normalizeLiveTransparency(undefined), DEFAULT_LIVE_TRANSPARENCY);
  assert.equal(normalizeLiveTransparency(""), DEFAULT_LIVE_TRANSPARENCY);
  assert.equal(normalizeLiveTransparency("abc"), DEFAULT_LIVE_TRANSPARENCY);
  assert.equal(normalizeLiveTransparency(true), DEFAULT_LIVE_TRANSPARENCY);
});

test("higher transparency strictly lowers effective opacity across all stops", () => {
  const stops = [0, 25, 50, 75, 100];
  for (const theme of ["dark", "light"]) {
    const metrics = stops.map((v) => computeLiveGlassMetrics(v, theme));
    for (let i = 1; i < metrics.length; i += 1) {
      const prev = metrics[i - 1].effective;
      const cur = metrics[i].effective;
      assert.ok(cur.shell < prev.shell, `${theme} shell must decrease at ${stops[i]}%`);
      assert.ok(cur.panel < prev.panel, `${theme} panel must decrease at ${stops[i]}%`);
      assert.ok(cur.card < prev.card, `${theme} card must decrease at ${stops[i]}%`);
      assert.ok(cur.composer < prev.composer, `${theme} composer must decrease at ${stops[i]}%`);
      assert.ok(cur.popover < prev.popover, `${theme} popover must decrease at ${stops[i]}%`);
    }
  }
});

test("surface hierarchy and non-stacking overlay alpha remain accurate", () => {
  for (const theme of ["dark", "light"]) {
    for (const v of [0, 25, 50, 75, 100]) {
      const { effective, layers } = computeLiveGlassMetrics(v, theme);
      assert.ok(effective.shell < effective.panel, `${theme}@${v}: shell < panel`);
      assert.ok(effective.panel < effective.card, `${theme}@${v}: panel < card`);
      assert.ok(effective.shell < effective.composer, `${theme}@${v}: shell < composer`);
      assert.ok(effective.card <= effective.popover, `${theme}@${v}: card <= popover`);

      // Verify composited formula matches target within rounding tolerance.
      const compositedPanel = 1 - (1 - layers.shell) * (1 - layers.panelOverlay);
      const compositedCard = 1 - (1 - layers.shell) * (1 - layers.cardOverlay);
      const compositedComposer = 1 - (1 - layers.shell) * (1 - layers.composerOverlay);
      assert.ok(Math.abs(compositedPanel - effective.panel) < 0.01);
      assert.ok(Math.abs(compositedCard - effective.card) < 0.01);
      assert.ok(Math.abs(compositedComposer - effective.composer) < 0.01);
    }
  }
});

test("computeLiveGlassVars emits valid CSS variables and adaptive text shadow", () => {
  const opaqueVars = computeLiveGlassVars(0, "dark");
  assert.equal(opaqueVars["--ol-transparency"], "0");
  assert.equal(opaqueVars["--ol-text-shadow"], "none");
  assert.match(opaqueVars["--ol-shell-bg"], /^rgba\(\d+, \d+, \d+, 0\.9\)$/);

  const midVars = computeLiveGlassVars(50, "dark");
  assert.equal(midVars["--ol-shell-bg"], "rgba(12, 14, 20, 0.18)");
  assert.equal(midVars["--ol-text-shadow"], "none");

  const maxVars = computeLiveGlassVars(100, "dark");
  assert.equal(maxVars["--ol-transparency"], "100");
  assert.match(maxVars["--ol-text-shadow"], /^0 1px 2px rgba\(0, 0, 0, 0\.\d+\)$/);

  const maxLightVars = computeLiveGlassVars(100, "light");
  assert.match(maxLightVars["--ol-text-shadow"], /^0 1px 2px rgba\(255, 255, 255, 0\.\d+\)$/);
});

test("applyLiveGlassVars updates element CSS custom properties directly", () => {
  const applied = new Map();
  const mockEl = {
    style: {
      setProperty(key, val) {
        applied.set(key, val);
      },
    },
  };
  applyLiveGlassVars(mockEl, 75, "light");
  assert.equal(applied.get("--ol-transparency"), "75");
  assert.ok(applied.has("--ol-shell-bg"));
  assert.ok(applied.has("--ol-panel-bg"));
  assert.ok(applied.has("--ol-card-bg"));
  assert.ok(applied.has("--ol-composer-bg"));
  assert.ok(applied.has("--ol-popover-bg"));
  assert.ok(applied.has("--ol-text-shadow"));

  // Null element is a safe no-op.
  assert.doesNotThrow(() => applyLiveGlassVars(null, 50, "dark"));
});
