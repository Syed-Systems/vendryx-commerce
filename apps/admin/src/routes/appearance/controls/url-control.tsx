import { ControlFrame, getControlId } from "./control-frame"
import type { ControlProps } from "./control-props"

export function UrlControl({ field, value, error, onChange }: ControlProps) {
  const url = typeof value === "string" ? value : ""
  const id = getControlId(field.path)

  return (
    <ControlFrame path={field.path} label={field.token.label} error={error}>
      <input
        id={id}
        type="url"
        value={url}
        onChange={(event) => onChange(event.currentTarget.value)}
        aria-invalid={Boolean(error)}
        aria-describedby={error ? id + "-error" : undefined}
        className="w-full rounded-md border border-ui-border-base bg-ui-bg-field px-3 py-2 text-sm text-ui-fg-base"
      />
    </ControlFrame>
  )
}
