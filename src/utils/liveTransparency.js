/**
 * Centralized Live Assistant transparency math and CSS custom property generator.
 *
 * Slider semantics:
 *   0   -> Almost opaque, maximum readability
 *   50  -> Balanced glass appearance (default, matching existing glass design)
 *   100 -> Maximum transparency (still keeping text, icons, and controls legible)
 *
 * All nested surface alphas are derived as exact overlay alphas over `.ol-shell`
 * so `1 - (1 - shellAlpha) * (1 - overlayAlpha) === targetEffectiveAlpha`,
 * avoiding unintentional multiplicative opacity stacking.
 */

export const DEFAULT_LIVE_TRANSPARENCY = 50;
export const MIN_LIVE_TRANSPARENCY = 0;
export const MAX_LIVE_TRANSPARENCY = 100;

/**
 * Normalizes any candidate transparency value to an integer within [0, 100].
 * Non-finite or non-numeric values fall back to DEFAULT_LIVE_TRANSPARENCY.
 */
export function normalizeLiveTransparency(value) {
  if (typeof value === "boolean" || value === null || value === undefined || value === "") {
    return DEFAULT_LIVE_TRANSPARENCY;
  }
  const num = Number(value);
  if (!Number.isFinite(num)) {
    return DEFAULT_LIVE_TRANSPARENCY;
  }
  return Math.min(MAX_LIVE_TRANSPARENCY, Math.max(MIN_LIVE_TRANSPARENCY, Math.round(num)));
}

export function resetLiveTransparency() {
  return DEFAULT_LIVE_TRANSPARENCY;
}

/**
 * Piecewise nonlinear interpolation through (0 -> low, 50 -> mid, 100 -> high).
 * Uses a gentle exponent below 50% for finer control near balanced glass, and
 * a nearly linear tail from 50% to 100% for predictable ultra-transparent tuning.
 */
function sampleCurve(transparency, at0, at50, at100) {
  const t = normalizeLiveTransparency(transparency);
  if (t <= 50) {
    const u = Math.pow(t / 50, 1.25);
    return at0 + (at50 - at0) * u;
  }
  const v = Math.pow((t - 50) / 50, 0.92);
  return at50 + (at100 - at50) * v;
}

/**
 * Computes the incremental alpha required for a child surface painted over
 * `.ol-shell` so the visually composited result matches `targetAlpha`.
 */
function overlayAlpha(shellAlpha, targetAlpha) {
  if (targetAlpha <= shellAlpha) return 0;
  const denom = Math.max(0.001, 1 - shellAlpha);
  return Math.min(1, Math.max(0, (targetAlpha - shellAlpha) / denom));
}

function roundAlpha(alpha) {
  return Number(Math.min(1, Math.max(0, alpha)).toFixed(3));
}

function rgba(rgb, alpha) {
  return `rgba(${rgb[0]}, ${rgb[1]}, ${rgb[2]}, ${roundAlpha(alpha)})`;
}

const THEME_PALETTES = {
  dark: {
    shellRgb: [12, 14, 20],
    panelRgb: [14, 17, 25],
    cardRgb: [16, 19, 28],
    composerRgb: [16, 19, 28],
    popoverRgb: [18, 21, 30],
    mergeRgb: [20, 23, 32],
    jumpRgb: [28, 32, 44],
    borderRgb: [255, 255, 255],
    chipRgb: [255, 255, 255],
    noticeRgb: [217, 119, 6],
    // Target effective opacities at [0%, 50%, 100%]
    shell: [0.9, 0.18, 0.04],
    panel: [0.94, 0.3, 0.09],
    card: [0.97, 0.46, 0.16],
    composer: [0.98, 0.44, 0.18],
    popover: [0.98, 0.88, 0.74],
    merge: [0.98, 0.92, 0.84],
    jump: [0.98, 0.92, 0.82],
    chip: [0.09, 0.07, 0.12],
    notice: [0.22, 0.14, 0.24],
    borderBase: [0.16, 0.14, 0.22],
    panelBorderBase: [0.12, 0.1, 0.16],
    cardBorderBase: [0.15, 0.13, 0.22],
    composerBorderBase: [0.2, 0.16, 0.26],
  },
  light: {
    shellRgb: [244, 247, 252],
    panelRgb: [248, 250, 254],
    cardRgb: [255, 255, 255],
    composerRgb: [255, 255, 255],
    popoverRgb: [252, 253, 255],
    mergeRgb: [250, 251, 255],
    jumpRgb: [252, 253, 255],
    borderRgb: [15, 23, 42],
    chipRgb: [255, 255, 255],
    noticeRgb: [217, 119, 6],
    shell: [0.92, 0.2, 0.05],
    panel: [0.95, 0.34, 0.1],
    card: [0.98, 0.5, 0.18],
    composer: [0.98, 0.5, 0.2],
    popover: [0.98, 0.9, 0.78],
    merge: [0.98, 0.92, 0.84],
    jump: [0.98, 0.92, 0.82],
    chip: [0.72, 0.58, 0.66],
    notice: [0.22, 0.15, 0.26],
    borderBase: [0.18, 0.16, 0.24],
    panelBorderBase: [0.13, 0.11, 0.18],
    cardBorderBase: [0.16, 0.14, 0.24],
    composerBorderBase: [0.2, 0.16, 0.26],
  },
};

/**
 * Returns effective composited opacities for testing and diagnostics, plus the
 * exact CSS custom properties applied to the Live Assistant root container.
 */
export function computeLiveGlassMetrics(transparency, theme = "dark") {
  const normalized = normalizeLiveTransparency(transparency);
  const mode = theme === "light" ? "light" : "dark";
  const palette = THEME_PALETTES[mode];

  const shellAlpha = roundAlpha(sampleCurve(normalized, ...palette.shell));
  const panelTarget = roundAlpha(sampleCurve(normalized, ...palette.panel));
  const cardTarget = roundAlpha(sampleCurve(normalized, ...palette.card));
  const composerTarget = roundAlpha(sampleCurve(normalized, ...palette.composer));
  const popoverTarget = roundAlpha(sampleCurve(normalized, ...palette.popover));
  const mergeTarget = roundAlpha(sampleCurve(normalized, ...palette.merge));
  const jumpTarget = roundAlpha(sampleCurve(normalized, ...palette.jump));
  const chipAlpha = roundAlpha(sampleCurve(normalized, ...palette.chip));
  const noticeAlpha = roundAlpha(sampleCurve(normalized, ...palette.notice));

  const panelOverlay = roundAlpha(overlayAlpha(shellAlpha, panelTarget));
  const cardOverlay = roundAlpha(overlayAlpha(shellAlpha, cardTarget));
  const composerOverlay = roundAlpha(overlayAlpha(shellAlpha, composerTarget));

  // Ramp a subtle text shadow gently past 55% transparency so text stays legible
  // over busy desktop content without adding haze at low/default transparency.
  const shadowStrength =
    normalized <= 55 ? 0 : roundAlpha(((normalized - 55) / 45) * (mode === "light" ? 0.55 : 0.72));
  const textShadow =
    shadowStrength <= 0
      ? "none"
      : mode === "light"
        ? `0 1px 2px rgba(255, 255, 255, ${shadowStrength})`
        : `0 1px 2px rgba(0, 0, 0, ${shadowStrength})`;

  const vars = {
    "--ol-transparency": String(normalized),
    "--ol-shell-bg": rgba(palette.shellRgb, shellAlpha),
    "--ol-panel-bg": rgba(palette.panelRgb, panelOverlay),
    "--ol-card-bg": rgba(palette.cardRgb, cardOverlay),
    "--ol-composer-bg": rgba(palette.composerRgb, composerOverlay),
    "--ol-popover-bg": rgba(palette.popoverRgb, popoverTarget),
    "--ol-merge-bg": rgba(palette.mergeRgb, mergeTarget),
    "--ol-jump-bg": rgba(palette.jumpRgb, jumpTarget),
    "--ol-chip-bg": rgba(palette.chipRgb, chipAlpha),
    "--ol-notice-bg": rgba(palette.noticeRgb, noticeAlpha),
    "--ol-shell-border": rgba(palette.borderRgb, sampleCurve(normalized, ...palette.borderBase)),
    "--ol-panel-border": rgba(
      palette.borderRgb,
      sampleCurve(normalized, ...palette.panelBorderBase),
    ),
    "--ol-card-border": rgba(palette.borderRgb, sampleCurve(normalized, ...palette.cardBorderBase)),
    "--ol-composer-border": rgba(
      palette.borderRgb,
      sampleCurve(normalized, ...palette.composerBorderBase),
    ),
    "--ol-text-shadow": textShadow,
  };

  return {
    transparency: normalized,
    theme: mode,
    effective: {
      shell: shellAlpha,
      panel: panelTarget,
      card: cardTarget,
      composer: composerTarget,
      popover: popoverTarget,
      merge: mergeTarget,
      jump: jumpTarget,
    },
    layers: {
      shell: shellAlpha,
      panelOverlay,
      cardOverlay,
      composerOverlay,
    },
    vars,
  };
}

export function computeLiveGlassVars(transparency, theme = "dark") {
  return computeLiveGlassMetrics(transparency, theme).vars;
}

export function applyLiveGlassVars(element, transparency, theme = "dark") {
  if (!element?.style?.setProperty) return;
  const vars = computeLiveGlassVars(transparency, theme);
  for (const [key, value] of Object.entries(vars)) {
    element.style.setProperty(key, value);
  }
}
