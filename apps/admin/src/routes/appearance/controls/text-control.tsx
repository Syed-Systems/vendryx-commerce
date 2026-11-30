import { ControlFrame, getControlId } from "./control-frame"
import type { ControlProps } from "./control-props"

export function TextControl({ field, value, error, onChange }: ControlProps) {
  const text = typeof value === "string" ? value : ""
  const id = getControlId(field.path)

  return (
    <ControlFrame path={field.path} label={field.token.label} error={error}>
      <input
        id={id}
        type="text"
        value={text}
        maxLength={field.token.max_length}
        onChange={(event) => onChange(event.currentTarget.value)}
        aria-invalid={Boolean(error)}
        aria-describedby={error ? id + "-error" : undefined}
        className="w-full rounded-md border border-ui-border-base bg-ui-bg-field px-3 py-2 text-sm text-ui-fg-base"
      />
    </ControlFrame>
  )
}
