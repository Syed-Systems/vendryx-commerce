import { useState } from "react"
import type { ChangeEvent } from "react"
import { Button } from "@medusajs/ui"
import { ControlFrame, getControlId } from "./control-frame"
import type { ControlProps } from "./control-props"

const MAX_IMAGE_SIZE = 5 * 1024 * 1024
const ACCEPTED_IMAGE_TYPES = ["image/png", "image/jpeg", "image/webp", "image/svg+xml"]

function getPreviewSource(value: string): string | null {
  if (value.startsWith("data:image/") || (value.startsWith("/") && !value.startsWith("//")) || /^https:\/\//i.test(value)) {
    return value
  }

  return null
}

export function ImageControl({ field, value, error, onChange }: ControlProps) {
  const [readError, setReadError] = useState<string | null>(null)
  const image = typeof value === "string" ? value : ""
  const id = getControlId(field.path)

  const handleFileChange = (event: ChangeEvent<HTMLInputElement>) => {
    const input = event.currentTarget
    const file = input.files?.[0]
    input.value = ""
    if (!file) return

    if (!ACCEPTED_IMAGE_TYPES.includes(file.type)) {
      const message = "Choose a PNG, JPEG, WebP, or SVG image."
      setReadError(message)
      return
    }

    if (file.size > MAX_IMAGE_SIZE) {
      const message = "Image must be 5 MB or smaller."
      setReadError(message)
      return
    }

    const reader = new FileReader()
    reader.onload = () => {
      if (typeof reader.result !== "string") {
        const message = "The image file could not be read."
        setReadError(message)
        return
      }

      setReadError(null)
      onChange(reader.result)
    }
    reader.onerror = () => {
      const message = "The image file could not be read."
      setReadError(message)
    }
    reader.readAsDataURL(file)
  }

  const previewSource = image ? getPreviewSource(image) : null

  return (
    <ControlFrame path={field.path} label={field.token.label} error={error ?? readError ?? undefined}>
      <div className="flex flex-col gap-y-2">
        <input
          id={id}
          type="file"
          accept={ACCEPTED_IMAGE_TYPES.join(",")}
          onChange={handleFileChange}
          aria-invalid={Boolean(error ?? readError)}
          aria-describedby={error || readError ? id + "-error" : undefined}
          className="block w-full text-sm text-ui-fg-base file:mr-3 file:rounded-md file:border-0 file:bg-ui-bg-subtle file:px-3 file:py-2 file:text-sm file:font-medium file:text-ui-fg-base"
        />
        {previewSource && (
          <div className="flex items-center gap-3">
            <img src={previewSource} alt={field.token.label + " preview"} className="max-h-24 max-w-48 rounded border border-ui-border-base object-contain" />
            <Button
              type="button"
              variant="secondary"
              size="small"
              onClick={() => {
                setReadError(null)
                onChange("")
              }}
            >
              Remove image
            </Button>
          </div>
        )}
      </div>
    </ControlFrame>
  )
}
