import { AlertCircle, AlertTriangle, CheckCircle2, Info, X } from "lucide-react";
import { IconButton } from "./IconButton";

const ICON_MAP = {
  info: Info,
  success: CheckCircle2,
  warning: AlertTriangle,
  danger: AlertCircle,
};

export function ToastStack({ toasts = [], onDismiss }) {
  if (toasts.length === 0) return null;

  return (
    <div className="ui-toast-stack" aria-live="polite" aria-atomic="true">
      {toasts.map((toast) => {
        const Icon = ICON_MAP[toast.tone] || Info;
        return (
          <div key={toast.id} className={`ui-toast ui-toast--${toast.tone || "info"}`}>
            <Icon size={15} strokeWidth={1.9} className="ui-toast__icon" aria-hidden="true" />
            <div className="ui-toast__body">
              {toast.title && <div className="ui-toast__title">{toast.title}</div>}
              {toast.message && <div className="ui-toast__msg">{toast.message}</div>}
            </div>
            <IconButton
              icon={X}
              label="Dismiss notification"
              size="sm"
              onClick={() => onDismiss?.(toast.id)}
            />
          </div>
        );
      })}
    </div>
  );
}
