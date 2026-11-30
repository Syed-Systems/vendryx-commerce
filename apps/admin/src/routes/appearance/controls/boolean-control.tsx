import { ControlFrame, getControlId } from "./control-frame"
import type { ControlProps } from "./control-props"

export function BooleanControl({ field, value, error, onChange }: ControlProps) {
  const id = getControlId(field.path)

  return (
    <ControlFrame path={field.path} label={field.token.label} error={error}>
      <div className="flex items-center gap-x-2">
        <input
          id={id}
          type="checkbox"
          checked={value === true}
          onChange={(event) => onChange(event.currentTarget.checked)}
          aria-invalid={Boolean(error)}
          aria-describedby={error ? id + "-error" : undefined}
          className="h-4 w-4 rounded border-ui-border-strong text-ui-fg-interactive"
        />
      </div>
    </ControlFrame>
  )
}
