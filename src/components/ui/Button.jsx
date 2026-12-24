import { Loader2 } from "lucide-react";

export function Button({
  children,
  variant = "primary",
  size = "md",
  fullWidth = false,
  loading = false,
  className = "",
  disabled = false,
  onClick,
  type = "button",
  icon: Icon,
  trailingIcon: TrailingIcon,
  title,
  ...props
}) {
  const classes = [
    "ui-btn",
    `ui-btn--${variant}`,
    `ui-btn--${size}`,
    fullWidth ? "ui-btn--full" : "",
    className,
  ]
    .filter(Boolean)
    .join(" ");

  const iconSize = size === "sm" ? 13 : size === "lg" ? 16 : 14;

  return (
    <button
      type={type}
      className={classes}
      disabled={disabled || loading}
      onClick={onClick}
      title={title}
      {...props}
    >
      {loading ? (
        <Loader2 size={iconSize} strokeWidth={2} className="spin" aria-hidden="true" />
      ) : (
        Icon && <Icon size={iconSize} strokeWidth={1.85} aria-hidden="true" />
      )}
      {children && <span>{children}</span>}
      {TrailingIcon && <TrailingIcon size={iconSize} strokeWidth={1.85} aria-hidden="true" />}
    </button>
  );
}
