export function Toggle({
  checked,
  onChange,
  label,
  description,
  disabled = false,
  tone = "accent",
}) {
  const toggleBtn = (
    <button
      type="button"
      role="switch"
      aria-checked={Boolean(checked)}
      aria-label={label}
      disabled={disabled}
      onClick={() => !disabled && onChange?.(!checked)}
      className={[
        "ui-toggle",
        checked ? "ui-toggle--checked" : "",
        tone === "success" ? "ui-toggle--success" : "",
      ]
        .filter(Boolean)
        .join(" ")}
    >
      <span className="ui-toggle__thumb" />
    </button>
  );

  if (!label && !description) {
    return toggleBtn;
  }

  return (
    <div className="ui-toggle-row">
      <div className="ui-toggle-row__info">
        {label && <span className="ui-toggle-row__label">{label}</span>}
        {description && <span className="ui-toggle-row__desc">{description}</span>}
      </div>
      {toggleBtn}
    </div>
  );
}
