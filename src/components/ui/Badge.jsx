export function Badge({ children, variant = "neutral", className = "", icon: Icon }) {
  const classes = ["ui-badge", `ui-badge--${variant}`, className]
    .filter(Boolean)
    .join(" ");

  return (
    <span className={classes}>
      {Icon && <Icon size={11} strokeWidth={2} aria-hidden="true" />}
      {children}
    </span>
  );
}
