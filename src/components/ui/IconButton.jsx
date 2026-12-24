export function IconButton({
  icon: Icon,
  label,
  size = "md",
  bordered = false,
  active = false,
  accent = false,
  danger = false,
  className = "",
  type = "button",
  disabled = false,
  onClick,
  ...props
}) {
  const classes = [
    "ui-icon-btn",
    `ui-icon-btn--${size}`,
    bordered ? "ui-icon-btn--bordered" : "",
    active ? "ui-icon-btn--active" : "",
    accent ? "ui-icon-btn--accent" : "",
    danger ? "ui-icon-btn--danger" : "",
    className,
  ]
    .filter(Boolean)
    .join(" ");

  const iconSize = size === "sm" ? 14 : size === "lg" ? 17 : 15;

  return (
    <button
      type={type}
      className={classes}
      aria-label={label}
      title={label}
      disabled={disabled}
      onClick={onClick}
      {...props}
    >
      {Icon && <Icon size={iconSize} strokeWidth={1.85} aria-hidden="true" />}
    </button>
  );
}
