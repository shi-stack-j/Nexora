import { useEffect, useId, useState } from "react";

/**
 * Centralized VeilCopilot brand identity primitives.
 * Matches public/brand/veilcopilot-mark.svg with theme-aware dark/light contrast.
 */

export const BRAND_NAME = "VeilCopilot";
export const BRAND_TAGLINE = "Your AI. Your Workspace. Your Control.";

function readIsLightTheme() {
  if (typeof document === "undefined") return false;
  return document.documentElement.getAttribute("data-theme") === "light";
}

function useIsLightTheme() {
  const [isLight, setIsLight] = useState(readIsLightTheme);

  useEffect(() => {
    if (typeof document === "undefined" || typeof MutationObserver === "undefined") {
      return undefined;
    }
    setIsLight(readIsLightTheme());
    const observer = new MutationObserver(() => setIsLight(readIsLightTheme()));
    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-theme"],
    });
    return () => observer.disconnect();
  }, []);

  return isLight;
}

/**
 * Scalable translucent overlapping geometric "V" mark with cyan spark accent.
 * Variants: "color" (theme-aware Cyber Cyan -> Luminous Violet), "mono-light", "mono-dark".
 */
export function BrandMark({
  size = 20,
  variant = "color",
  className = "",
  label = BRAND_NAME,
  withAccent = true,
}) {
  const rawId = useId();
  const uid = `vc-${rawId.replace(/[^a-zA-Z0-9_-]/g, "")}`;
  const isLight = useIsLightTheme();
  const isMonoLight = variant === "mono-light";
  const isMonoDark = variant === "mono-dark";
  const isMono = isMonoLight || isMonoDark;
  const monoFill = isMonoLight ? "#FFFFFF" : "#0B0F19";

  const rightGradId = `${uid}-right`;
  const leftGradId = `${uid}-left`;
  const sparkGradId = `${uid}-spark`;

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
      {!isMono && (
        <defs>
          <linearGradient id={rightGradId} x1="106" y1="22" x2="54" y2="108" gradientUnits="userSpaceOnUse">
            <stop offset="0%" stopColor={isLight ? "#6D28D9" : "#7C3AED"} />
            <stop offset="58%" stopColor={isLight ? "#4F46E5" : "#5B4DF0"} />
            <stop offset="100%" stopColor={isLight ? "#0891B2" : "#00F2FE"} />
          </linearGradient>
          <linearGradient id={leftGradId} x1="20" y1="22" x2="76" y2="108" gradientUnits="userSpaceOnUse">
            <stop offset="0%" stopColor={isLight ? "#0891B2" : "#00F2FE"} />
            <stop offset="62%" stopColor={isLight ? "#0284C7" : "#22A8F6"} />
            <stop offset="100%" stopColor="#7C3AED" />
          </linearGradient>
          <linearGradient id={sparkGradId} x1="64" y1="15" x2="64" y2="51" gradientUnits="userSpaceOnUse">
            <stop offset="0%" stopColor={isLight ? "#00D4E6" : "#FFFFFF"} />
            <stop offset="45%" stopColor={isLight ? "#0891B2" : "#00F2FE"} />
            <stop offset="100%" stopColor="#7C3AED" />
          </linearGradient>
        </defs>
      )}

      <path
        d="M89.2 22H104.8C109.2 22 112.1 26.5 110.3 30.5L78.1 102.6C76.9 105.3 74.2 107 71.2 107H55.6C51.2 107 48.3 102.5 50.1 98.5L82.3 26.4C83.5 23.7 86.2 22 89.2 22Z"
        fill={isMono ? monoFill : `url(#${rightGradId})`}
        fillOpacity={isMono ? 0.72 : isLight ? 0.86 : 0.8}
      />
      <path
        d="M23.2 22H38.8C41.8 22 44.5 23.7 45.7 26.4L77.9 98.5C79.7 102.5 76.8 107 72.4 107H56.8C53.8 107 51.1 105.3 49.9 102.6L17.7 30.5C15.9 26.5 18.8 22 23.2 22Z"
        fill={isMono ? monoFill : `url(#${leftGradId})`}
        fillOpacity={isMono ? 0.92 : isLight ? 0.88 : 0.86}
      />
      {!isMono && (
        <path
          d="M64 67.5L73.5 89.2C75.1 92.8 74.3 97.1 71.6 100.0C68.9 102.9 64 104.2 64 104.2C64 104.2 59.1 102.9 56.4 100.0C53.7 97.1 52.9 92.8 54.5 89.2L64 67.5Z"
          fill={isLight ? "#0891B2" : "#00F2FE"}
          fillOpacity="0.28"
        />
      )}
      {withAccent && !isMono && (
        <>
          <path
            d="M64 15L68.4 28.6L82 33L68.4 37.4L64 51L59.6 37.4L46 33L59.6 28.6Z"
            fill={`url(#${sparkGradId})`}
          />
          <circle cx="64" cy="33" r="3.2" fill="#FFFFFF" />
        </>
      )}
    </svg>
  );
}

/**
 * Horizontal VeilCopilot lockup (V mark + two-tone Veil/Copilot wordmark + optional subtitle).
 */
export function BrandLogo({
  markSize = 20,
  subtitle = "",
  variant = "color",
  className = "",
}) {
  const isLight = useIsLightTheme();
  const isMonoLight = variant === "mono-light";
  const isMonoDark = variant === "mono-dark";

  const veilColor = isMonoLight
    ? "#FFFFFF"
    : isMonoDark
      ? "#0B0F19"
      : isLight
        ? "#0B0F19"
        : "#FFFFFF";

  const copilotStyle = isMonoLight
    ? { color: "#FFFFFF" }
    : isMonoDark
      ? { color: "#0B0F19" }
      : isLight
        ? {
            backgroundImage: "linear-gradient(90deg, #0284C7 0%, #7C3AED 100%)",
            WebkitBackgroundClip: "text",
            backgroundClip: "text",
            color: "transparent",
          }
        : { color: "#00F2FE" };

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
            letterSpacing: "-0.01em",
            fontSize: 13.5,
            whiteSpace: "nowrap",
          }}
        >
          <span style={{ color: veilColor }}>Veil</span>
          <span style={copilotStyle}>Copilot</span>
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
