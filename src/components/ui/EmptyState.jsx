export function EmptyState({ icon: Icon, title, description, action, className = "" }) {
  return (
    <div className={`ui-empty ${className}`}>
      {Icon && (
        <div className="ui-empty__icon">
          <Icon size={20} strokeWidth={1.75} aria-hidden="true" />
        </div>
      )}
      {title && <h4 className="ui-empty__title">{title}</h4>}
      {description && <p className="ui-empty__desc">{description}</p>}
      {action && <div className="ui-empty__action">{action}</div>}
    </div>
  );
}
