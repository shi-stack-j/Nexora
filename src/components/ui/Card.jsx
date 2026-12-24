export function Card({
  children,
  className = "",
  title,
  subtitle,
  action,
  interactive = false,
  selected = false,
  flush = false,
}) {
  const classes = [
    "ui-card",
    interactive ? "ui-card--interactive" : "",
    selected ? "ui-card--selected" : "",
    flush ? "ui-card--flush" : "",
    className,
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <div className={classes}>
      {(title || subtitle || action) && (
        <div className="ui-card__header">
          <div>
            {title && <h3 className="ui-card__title">{title}</h3>}
            {subtitle && <p className="ui-card__subtitle">{subtitle}</p>}
          </div>
          {action && <div className="ui-card__action">{action}</div>}
        </div>
      )}
      {children}
    </div>
  );
}
