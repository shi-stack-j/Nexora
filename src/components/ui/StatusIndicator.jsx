export function StatusIndicator({
  label,
  tone = "neutral",
  pulse = false,
  className = "",
}) {
  const classes = [
    "ui-status",
    `ui-status--${tone}`,
    pulse ? "ui-status--pulse" : "",
    className,
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <span className={classes}>
      <span className="ui-status__dot" aria-hidden="true" />
      {label && <span>{label}</span>}
    </span>
  );
}
