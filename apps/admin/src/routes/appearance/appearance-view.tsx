import { Button, Container, Heading, Text, toast } from "@medusajs/ui"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { Fragment, useEffect, useMemo, useRef, useState } from "react"
import { SingleColumnPage } from "../../components/layout/pages"
import { sdk } from "../../lib/client"
import { STHENO_STOREFRONT_URL } from "../../lib/storefront"
import { TokenControl, getAppearanceFields, getAppearanceValues } from "./controls"
import type { AppearanceDocument, AppearanceField, AppearanceValues, ThemeSummary } from "./controls"

interface ThemeListResponse {
  themes: ThemeSummary[]
}

interface SaveAppearanceRequest {
  theme_id: string
  values: AppearanceValues
}

interface PreviewResponse {
  html: string
}

interface ApiFieldError {
  path: string
  message: string
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null
}

function getApiFieldErrors(error: unknown): ApiFieldError[] {
  const pending: unknown[] = [error]
  const seen = new Set<object>()

  while (pending.length > 0) {
    const candidate = pending.shift()

    if (typeof candidate === "string") {
      try {
        pending.push(JSON.parse(candidate))
      } catch {
        // The error message may be plain text rather than a serialized response.
      }
      continue
    }

    if (!isRecord(candidate) || seen.has(candidate)) continue
    seen.add(candidate)

    if (Array.isArray(candidate.errors)) {
      const errors = candidate.errors.flatMap((entry): ApiFieldError[] => {
        if (!isRecord(entry) || typeof entry.path !== "string" || typeof entry.message !== "string") {
          return []
        }

        return [{
          path: entry.path.replace(/^(appearance\.)?values\./, ""),
          message: entry.message,
        }]
      })

      if (errors.length > 0) return errors
    }

    pending.push(candidate.body, candidate.data, candidate.response, candidate.cause, candidate.message)
  }

  return []
}

function getSaveValues(fields: AppearanceField[], values: AppearanceValues): AppearanceValues {
  const nextValues = { ...values }

  for (const field of fields) {
    if (field.token.type === "url" && nextValues[field.path] === "") {
      delete nextValues[field.path]
    }
  }

  return nextValues
}

const EMPTY_PREVIEW_HTML =
  "<!doctype html><html lang='en'><head><meta charset='utf-8'><meta name='viewport' content='width=device-width,initial-scale=1'></head><body style='font:16px system-ui;padding:2rem;color:#64748b'>Choose a theme to preview.</body></html>"

export function AppearanceView() {
  const queryClient = useQueryClient()
  const hasInitialized = useRef(false)
  const previewRequestId = useRef(0)
  const [selectedThemeId, setSelectedThemeId] = useState<string | null>(null)
  const [values, setValues] = useState<AppearanceValues>({})
  const [fieldErrors, setFieldErrors] = useState<Record<string, string>>({})
  const [saveError, setSaveError] = useState<string | null>(null)
  const [previewHtml, setPreviewHtml] = useState<string | null>(null)
  const [previewError, setPreviewError] = useState(false)
  const [previewUpdating, setPreviewUpdating] = useState(false)
  const [isDirty, setIsDirty] = useState(false)

  const themesQuery = useQuery({
    queryKey: ["admin-themes"],
    queryFn: () => sdk.client.fetch<ThemeListResponse>("/admin/themes", { method: "GET" }),
  })
  const appearanceQuery = useQuery({
    queryKey: ["admin-appearance"],
    queryFn: () => sdk.client.fetch<AppearanceDocument>("/admin/appearance", { method: "GET" }),
  })

  const themes = themesQuery.data?.themes ?? []
  const selectedTheme = themes.find((theme) => theme.id === selectedThemeId)
  const fields = useMemo(
    () => selectedTheme ? getAppearanceFields(selectedTheme.schema) : [],
    [selectedTheme]
  )

  useEffect(() => {
    const savedAppearance = appearanceQuery.data
    const loadedThemes = themesQuery.data?.themes
    if (!savedAppearance || !loadedThemes || hasInitialized.current) return

    const activeThemeId = savedAppearance.theme_id ?? null
    const activeTheme = loadedThemes.find((theme) => theme.id === activeThemeId)
    setSelectedThemeId(activeThemeId)
    setValues(activeTheme ? getAppearanceValues(activeTheme.schema, savedAppearance.values ?? {}) : {})
    hasInitialized.current = true
  }, [appearanceQuery.data, themesQuery.data])

  const saveMutation = useMutation({
    mutationFn: (payload: SaveAppearanceRequest) =>
      sdk.client.fetch<AppearanceDocument>("/admin/appearance", {
        method: "PUT",
        body: payload,
      }),
    onSuccess: (savedAppearance) => {
      queryClient.setQueryData(["admin-appearance"], savedAppearance)
    },
  })

  useEffect(() => {
    if (!selectedTheme || !selectedThemeId) {
      setPreviewUpdating(false)
      setPreviewError(false)
      return
    }

    const requestId = ++previewRequestId.current
    const previewValues = getSaveValues(fields, values)
    setPreviewUpdating(true)
    setPreviewError(false)

    const timer = window.setTimeout(() => {
      void sdk.client.fetch<PreviewResponse>("/admin/appearance/preview", {
        method: "POST",
        body: {
          theme_id: selectedThemeId,
          values: previewValues,
        },
      }).then((response) => {
        if (requestId !== previewRequestId.current) return
        if (typeof response.html !== "string") throw new Error("Preview response did not contain HTML")
        setPreviewHtml(response.html)
        setPreviewError(false)
        setPreviewUpdating(false)
      }).catch(() => {
        if (requestId !== previewRequestId.current) return
        setPreviewError(true)
        setPreviewUpdating(false)
      })
    }, 300)

    return () => {
      window.clearTimeout(timer)
      if (previewRequestId.current === requestId) {
        previewRequestId.current += 1
      }
    }
  }, [selectedTheme, selectedThemeId, fields, values])

  const handleThemeChange = (themeId: string) => {
    const theme = themes.find((item) => item.id === themeId)
    setSelectedThemeId(theme?.id ?? null)
    setValues(theme ? getAppearanceValues(theme.schema, {}) : {})
    setFieldErrors({})
    setSaveError(null)
    setIsDirty(Boolean(theme))
  }

  const handleValueChange = (field: AppearanceField, value: string | number | boolean | null) => {
    if (field.token.type === "image") {
      const payload = {
        theme_id: selectedThemeId,
        values: getSaveValues(fields, { ...values, [field.path]: value }),
      }
      if (new TextEncoder().encode(JSON.stringify(payload)).length > 2 * 1024 * 1024) {
        setFieldErrors((errors) => ({
          ...errors,
          [field.path]: "This image would exceed the 2 MB limit for the appearance settings. Choose a smaller file.",
        }))
        return
      }
    }
    setValues((previous) => ({ ...previous, [field.path]: value }))
    setFieldErrors((previous) => {
      const next = { ...previous }
      delete next[field.path]
      return next
    })
    setSaveError(null)
    setIsDirty(true)
  }

  const handleSave = async (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (!selectedTheme || !selectedThemeId) return

    setFieldErrors({})
    setSaveError(null)
    const saveValues = getSaveValues(fields, values)

    try {
      const saved = await saveMutation.mutateAsync({
        theme_id: selectedThemeId,
        values: saveValues,
      })
      const savedValues = saved.values ?? saveValues
      setSelectedThemeId(saved.theme_id ?? selectedThemeId)
      setValues(getAppearanceValues(selectedTheme.schema, savedValues))
      setIsDirty(false)
      toast.success("Appearance saved")
    } catch (error) {
      const validationErrors = getApiFieldErrors(error)
      const knownPaths = new Set(fields.map((field) => field.path))
      const nextErrors: Record<string, string> = {}
      let hasUnmatchedError = false

      for (const validationError of validationErrors) {
        if (knownPaths.has(validationError.path)) {
          nextErrors[validationError.path] = nextErrors[validationError.path]
            ? nextErrors[validationError.path] + " " + validationError.message
            : validationError.message
        } else {
          hasUnmatchedError = true
        }
      }

      setFieldErrors(nextErrors)
      setSaveError(
        validationErrors.length === 0 || hasUnmatchedError
          ? "Could not save appearance. Your changes are still here; try again."
          : null
      )
    }
  }

  const handleDiscard = () => {
    const savedAppearance = appearanceQuery.data
    if (!savedAppearance) return

    const savedThemeId = savedAppearance.theme_id ?? null
    const savedTheme = themes.find((theme) => theme.id === savedThemeId)
    setSelectedThemeId(savedThemeId)
    setValues(savedTheme ? getAppearanceValues(savedTheme.schema, savedAppearance.values ?? {}) : {})
    setFieldErrors({})
    setSaveError(null)
    setIsDirty(false)
  }

  const isLoading = themesQuery.isPending || appearanceQuery.isPending

  return (
    <SingleColumnPage widgets={{ before: [], after: [] }}>
      <div className="flex flex-col gap-y-6 pb-10">
        <div className="flex flex-wrap items-start justify-between gap-4">
          <div>
            <Heading level="h1">Appearance</Heading>
            <Text className="mt-1 max-w-2xl text-sm text-ui-fg-subtle">
              Edit the settings declared by a theme. Changes stay in this draft until you save.
            </Text>
          </div>
          <div className="flex items-center gap-2">
            <Button
              type="button"
              variant="secondary"
              disabled={!isDirty || saveMutation.isPending}
              onClick={handleDiscard}
            >
              Discard changes
            </Button>
            <Button
              type="submit"
              form="appearance-form"
              disabled={!selectedTheme || !isDirty || saveMutation.isPending}
              isLoading={saveMutation.isPending}
            >
              Save appearance
            </Button>
          </div>
        </div>

        {(themesQuery.isError || appearanceQuery.isError) && (
          <div role="alert" className="rounded-lg border border-ui-border-error bg-ui-bg-field px-4 py-3">
            <Text className="text-sm text-ui-fg-error">
              Could not load appearance settings. Try again when the appearance service is available.
            </Text>
            <Button
              type="button"
              variant="secondary"
              size="small"
              className="mt-2"
              onClick={() => {
                void themesQuery.refetch()
                void appearanceQuery.refetch()
              }}
            >
              Retry loading
            </Button>
          </div>
        )}

        {isLoading && (
          <Container>
            <Text className="text-sm text-ui-fg-subtle">Loading appearance settings...</Text>
          </Container>
        )}

        {!isLoading && !themesQuery.isError && !appearanceQuery.isError && (
          <form id="appearance-form" onSubmit={handleSave}>
            <div className="grid grid-cols-1 gap-6 xl:grid-cols-[minmax(0,1fr)_minmax(24rem,0.95fr)]">
              <Container>
                <div className="flex flex-col gap-y-5">
                  <div className="flex flex-col gap-y-1.5">
                    <label htmlFor="appearance-theme" className="text-sm font-medium text-ui-fg-base">
                      Theme
                    </label>
                    <select
                      id="appearance-theme"
                      aria-label="Theme"
                      value={selectedThemeId ?? ""}
                      onChange={(event) => handleThemeChange(event.currentTarget.value)}
                      className="w-full rounded-md border border-ui-border-base bg-ui-bg-field px-3 py-2 text-sm text-ui-fg-base"
                    >
                      <option value="">Choose a theme</option>
                      {themes.map((theme) => (
                        <option key={theme.id} value={theme.id}>{theme.name}</option>
                      ))}
                    </select>
                  </div>

                  {!selectedTheme && (
                    <div className="rounded-lg border border-ui-border-base bg-ui-bg-subtle px-4 py-5">
                      <Heading level="h2" className="text-base">Choose a theme to edit appearance</Heading>
                      <Text className="mt-1 text-sm text-ui-fg-subtle">
                        Select an available theme to load its settings. Your active theme will not change until you save.
                      </Text>
                    </div>
                  )}

                  {selectedThemeId && !selectedTheme && (
                    <div role="alert" className="rounded-lg border border-ui-border-error px-4 py-3 text-sm text-ui-fg-error">
                      The active theme definition is not available.
                    </div>
                  )}

                  {selectedTheme && (
                    <div className="flex flex-col gap-y-5">
                      <div>
                        <Heading level="h2" className="text-base">{selectedTheme.name} settings</Heading>
                        <Text className="mt-1 text-xs text-ui-fg-subtle">
                          Controls are generated in the order declared by this theme.
                        </Text>
                      </div>

                      <div className="flex flex-col gap-y-5">
                        {fields.map((field, index) => {
                          const previous = fields[index - 1]
                          const startsSection = Boolean(
                            field.sectionType && field.groupKey !== previous?.groupKey
                          )

                          return (
                            <Fragment key={field.groupKey + ":" + field.path}>
                              {startsSection && (
                                <Heading level="h3" className="border-t border-ui-border-base pt-4 text-sm">
                                  {field.sectionType} section
                                </Heading>
                              )}
                              <TokenControl
                                field={field}
                                value={values[field.path]}
                                error={fieldErrors[field.path]}
                                onChange={(value) => handleValueChange(field, value)}
                              />
                            </Fragment>
                          )
                        })}
                      </div>
                    </div>
                  )}
                </div>
              </Container>

              <Container className="flex min-h-[32rem] flex-col overflow-hidden p-0">
                <div className="flex items-center justify-between gap-3 border-b border-ui-border-base px-4 py-3">
                  <div>
                    <Heading level="h2" className="text-sm">Live storefront preview</Heading>
                    <Text className="text-xs text-ui-fg-subtle">
                      {selectedTheme ? selectedTheme.name : "Current storefront"}
                    </Text>
                  </div>
                  <a
                    href={STHENO_STOREFRONT_URL}
                    target="_blank"
                    rel="noreferrer"
                    className="text-xs font-medium text-ui-fg-interactive hover:underline"
                  >
                    Open storefront
                  </a>
                </div>
                {(previewUpdating || previewError) && (
                  <div
                    role={previewError ? "status" : undefined}
                    className="border-b border-ui-border-base px-4 py-2 text-xs text-ui-fg-subtle"
                  >
                    {previewError
                      ? "Preview could not be refreshed. Showing the last available preview."
                      : "Updating preview..."}
                  </div>
                )}
                <iframe
                  srcDoc={previewHtml ?? EMPTY_PREVIEW_HTML}
                  title="Live storefront preview"
                  loading="lazy"
                  sandbox=""
                  className="min-h-[32rem] w-full flex-1 border-0 bg-ui-bg-base"
                />
              </Container>
            </div>

            {saveError && (
              <div role="alert" className="mt-4 rounded-lg border border-ui-border-error bg-ui-bg-field px-4 py-3">
                <Text className="text-sm text-ui-fg-error">{saveError}</Text>
              </div>
            )}
          </form>
        )}
      </div>
    </SingleColumnPage>
  )
}
