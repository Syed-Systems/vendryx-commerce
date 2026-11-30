import type { ReactNode } from "react"

export function getControlId(path: string): string {
  return "appearance-" + path.replace(/[^a-zA-Z0-9_-]/g, "-")
}

export function ControlFrame({
  path,
  label,
  error,
  children,
}: {
  path: string
  label: string
  error?: string
  children: ReactNode
}) {
  return (
    <div
      className="flex flex-col gap-y-1.5"
      data-testid={"appearance-field-" + path}
      data-appearance-path={path}
    >
      <label
        htmlFor={getControlId(path)}
        className="text-sm font-medium text-ui-fg-base"
      >
        {label}
      </label>
      {children}
      {error && (
        <p
          id={getControlId(path) + "-error"}
          role="alert"
          className="text-xs text-ui-fg-error"
        >
          {error}
        </p>
      )}
    </div>
  )
}
