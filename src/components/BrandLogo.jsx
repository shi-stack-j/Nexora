/**
 * Centralized Nexora brand identity primitives.
 * Uses Cool Industrial palette tokens from tokens.css so dark/light themes stay consistent.
 */

export const BRAND_NAME = "Nexora";
export const BRAND_TAGLINE = "Your AI. Your Workspace. Your Control.";

/**
 * Scalable geometric "N" mark representing intelligence, connection, and continuity.
 * Variants: "color" (theme-aware Cool Industrial + Lime notch), "mono-light", "mono-dark".
 */
export function BrandMark({
  size = 20,
  variant = "color",
  className = "",
  label = BRAND_NAME,
  withAccent = true,
}) {
  const isMonoLight = variant === "mono-light";
  const isMonoDark = variant === "mono-dark";

  const leftFill = isMonoLight
    ? "var(--brand-ice-silver, #DCE2E4)"
    : isMonoDark
      ? "var(--brand-graphite, #38444B)"
      : "var(--brand-mark-secondary, #8F9AA1)";

  const primaryFill = isMonoLight
    ? "var(--brand-ice-silver, #DCE2E4)"
    : isMonoDark
      ? "var(--brand-graphite, #38444B)"
      : "var(--brand-mark-primary, #DCE2E4)";

  const bevelFill =
    isMonoLight || isMonoDark ? "none" : "var(--brand-mark-bevel, #38444B)";

  const accentFill = "var(--brand-lime, #C8D463)";

  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 128 128"
      width={size}
      height={size}
      fill="none"
      role="img"
      aria-label={label}
      className={className}
      style={{ display: "block", flexShrink: 0 }}
    >
      <path
        d="M22 104V26c0-4.418 3.582-8 8-8h14c4.418 0 8 3.582 8 8v78c0 4.418-3.582 8-8 8H30c-4.418 0-8-3.582-8-8Z"
        fill={leftFill}
      />
      <path
        d="M76 26c0-4.418 3.582-8 8-8h14c4.418 0 8 3.582 8 8v76c0 4.418-3.582 8-8 8H84c-4.418 0-8-3.582-8-8V26Z"
        fill={primaryFill}
      />
      <path
        d="M30 18h14.5L98 102c1.9 3 0.2 8-3.8 8H80.5L26 26c-1.9-3-0.2-8 4-8Z"
        fill={primaryFill}
      />
      {bevelFill !== "none" && (
        <path
          d="M52 54l24 38V68L52 30v24Z"
          fill={bevelFill}
          opacity="0.6"
        />
      )}
      {withAccent && !isMonoLight && !isMonoDark && (
        <path d="M90 18h8c4.418 0 8 3.582 8 8v10L90 18Z" fill={accentFill} />
      )}
    </svg>
  );
}

/**
 * Horizontal Nexora lockup (mark + wordmark + optional compact subtitle).
 */
export function BrandLogo({
  markSize = 20,
  subtitle = "",
  variant = "color",
  className = "",
}) {
  return (
    <span
      className={className}
      style={{
        display: "inline-flex",
        alignItems: "center",
        gap: 9,
        minWidth: 0,
      }}
    >
      <BrandMark size={markSize} variant={variant} />
      <span style={{ display: "flex", flexDirection: "column", minWidth: 0, lineHeight: 1.15 }}>
        <span
          style={{
            fontWeight: 600,
            letterSpacing: "0.06em",
            fontSize: 13.5,
            color: "var(--brand-wordmark, var(--text-primary))",
            whiteSpace: "nowrap",
          }}
        >
          {BRAND_NAME.toUpperCase()}
        </span>
        {subtitle && (
          <span
            style={{
              fontSize: 10.5,
              color: "var(--text-muted)",
              whiteSpace: "nowrap",
              overflow: "hidden",
              textOverflow: "ellipsis",
            }}
          >
            {subtitle}
          </span>
        )}
      </span>
    </span>
  );
}
