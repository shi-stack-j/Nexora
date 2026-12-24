export function Tooltip({ content, position = "top", children }) {
  if (!content) return children;
  return (
    <span className="ui-tooltip-wrap">
      {children}
      <span className={`ui-tooltip ui-tooltip--${position}`} role="tooltip">
        {content}
      </span>
    </span>
  );
}
