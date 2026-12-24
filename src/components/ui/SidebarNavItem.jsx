export function SidebarNavItem({
  icon: Icon,
  label,
  active = false,
  trailing,
  onClick,
  title,
}) {
  return (
    <button
      type="button"
      className={`ui-nav-item ${active ? "ui-nav-item--active" : ""}`}
      aria-current={active ? "page" : undefined}
      onClick={onClick}
      title={title}
    >
      <span className="ui-nav-item__main">
        {Icon && (
          <Icon
            size={15}
            strokeWidth={1.85}
            className="ui-nav-item__icon"
            aria-hidden="true"
          />
        )}
        <span className="truncate">{label}</span>
      </span>
      {trailing}
    </button>
  );
}
