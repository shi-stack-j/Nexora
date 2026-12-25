import { useId } from "react";

export function Textarea({
  label,
  hint,
  error,
  className = "",
  containerClassName = "",
  id,
  ...props
}) {
  const generatedId = useId();
  const areaId = id || generatedId;

  return (
    <div className={`ui-field ${containerClassName}`}>
      {label && (
        <label htmlFor={areaId} className="ui-field__label">
          {label}
        </label>
      )}
      <textarea
        id={areaId}
        className={`ui-textarea ${error ? "ui-textarea--error" : ""} ${className}`}
        autoComplete="off"
        autoCorrect="off"
        autoCapitalize="none"
        spellCheck={false}
        writingsuggestions="false"
        {...props}
      />
      {error ? (
        <p className="ui-field__error">{error}</p>
      ) : (
        hint && <p className="ui-field__hint">{hint}</p>
      )}
    </div>
  );
}
