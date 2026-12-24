import { AlertCircle, AlertTriangle, CheckCircle2, Info } from "lucide-react";

const ICON_MAP = {
  info: Info,
  success: CheckCircle2,
  warning: AlertTriangle,
  danger: AlertCircle,
};

export function Callout({ tone = "info", title, children, action, className = "" }) {
  const Icon = ICON_MAP[tone] || Info;
  return (
    <div className={`ui-callout ui-callout--${tone} ${className}`} role={tone === "danger" ? "alert" : "note"}>
      <Icon size={15} strokeWidth={1.9} className="ui-callout__icon" aria-hidden="true" />
      <div className="ui-callout__content">
        {title && <div className="ui-callout__title">{title}</div>}
        <div>{children}</div>
      </div>
      {action && <div>{action}</div>}
    </div>
  );
}
