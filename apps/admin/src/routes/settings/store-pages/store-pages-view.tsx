import { Badge, Button, Container, Heading, StatusBadge, Text, toast } from "@medusajs/ui"
import { useState, type FormEvent } from "react"
import { useTranslation } from "react-i18next"
import { SingleColumnPage } from "../../../components/layout/pages"
import {
  useCreateStorePage,
  useDeleteStorePage,
  useStorePages,
  useUpdateStorePage,
  type StorePage,
} from "../../../hooks/api/store-pages"

type StorePageField = "handle" | "title" | "body"

interface StorePageFormState {
  handle: string
  title: string
  body: string
  published: boolean
}

const EMPTY_FORM_STATE: StorePageFormState = {
  handle: "",
  title: "",
  body: "",
  published: false,
}

const KNOWN_FIELDS = new Set<StorePageField>(["handle", "title", "body"])

const CODE_TO_FIELD: Record<string, StorePageField> = {
  invalid_store_page_handle: "handle",
  entity_already_exists: "handle",
  invalid_store_page_title: "title",
  invalid_richtext: "body",
  invalid_store_page_body: "body",
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null
}

function extractStorePageErrors(
  error: unknown,
  fallbackMessage: string
): {
  fieldErrors: Partial<Record<StorePageField, string>>
  formError: string | null
} {
  const fieldErrors: Partial<Record<StorePageField, string>> = {}
  const pending: unknown[] = [error]
  const seen = new Set<object>()
  let extractedMessage: string | null = null

  while (pending.length > 0) {
    const candidate = pending.shift()

    if (typeof candidate === "string") {
      try {
        pending.push(JSON.parse(candidate))
      } catch {
        if (!extractedMessage && candidate.trim().length > 0) {
          extractedMessage = candidate
        }
      }
      continue
    }

    if (!isRecord(candidate) || seen.has(candidate)) {
      continue
    }
    seen.add(candidate)

    if (Array.isArray(candidate.errors)) {
      for (const entry of candidate.errors) {
        if (!isRecord(entry) || typeof entry.path !== "string" || typeof entry.message !== "string") {
          continue
        }
        const normalizedPath = entry.path.replace(/^store_page\./, "")
        if (KNOWN_FIELDS.has(normalizedPath as StorePageField)) {
          const field = normalizedPath as StorePageField
          fieldErrors[field] = fieldErrors[field]
            ? `${fieldErrors[field]} ${entry.message}`
            : entry.message
        } else if (!extractedMessage) {
          extractedMessage = entry.message
        }
      }
    }

    if (typeof candidate.code === "string" && typeof candidate.message === "string") {
      const mappedField = CODE_TO_FIELD[candidate.code]
      if (mappedField && !fieldErrors[mappedField]) {
        fieldErrors[mappedField] = candidate.message
      }
    }

    if (!extractedMessage && typeof candidate.message === "string" && candidate.message.trim().length > 0) {
      extractedMessage = candidate.message
    }

    pending.push(candidate.body, candidate.data, candidate.response, candidate.cause, candidate.message)
  }

  const hasFieldErrors = Object.keys(fieldErrors).length > 0
  return {
    fieldErrors,
    formError: hasFieldErrors ? null : extractedMessage || fallbackMessage,
  }
}

export function StorePagesView() {
  const { t } = useTranslation()
  const pagesQuery = useStorePages()
  const createMutation = useCreateStorePage()
  const updateMutation = useUpdateStorePage()
  const deleteMutation = useDeleteStorePage()

  const [editingPage, setEditingPage] = useState<StorePage | null>(null)
  const [formState, setFormState] = useState<StorePageFormState>(EMPTY_FORM_STATE)
  const [fieldErrors, setFieldErrors] = useState<Partial<Record<StorePageField, string>>>({})
  const [formError, setFormError] = useState<string | null>(null)
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null)
  const [togglingId, setTogglingId] = useState<string | null>(null)
  const [deletingId, setDeletingId] = useState<string | null>(null)

  const pages = pagesQuery.data?.store_pages ?? []
  const isEditing = editingPage !== null
  const isFormSubmitting = createMutation.isPending || (isEditing && updateMutation.isPending && togglingId === null)

  const resetToCreateMode = () => {
    setEditingPage(null)
    setFormState(EMPTY_FORM_STATE)
    setFieldErrors({})
    setFormError(null)
  }

  const handleOpenEdit = (page: StorePage) => {
    setEditingPage(page)
    setFormState({
      handle: page.handle,
      title: page.title,
      body: page.body,
      published: page.published,
    })
    setFieldErrors({})
    setFormError(null)
    setConfirmDeleteId(null)
  }

  const updateField = <K extends keyof StorePageFormState>(
    field: K,
    value: StorePageFormState[K]
  ) => {
    setFormState((prev) => ({ ...prev, [field]: value }))
    const errorField: StorePageField | null =
      field === "handle"
        ? "handle"
        : field === "title"
          ? "title"
          : field === "body"
            ? "body"
            : null
    if (errorField) {
      setFieldErrors((prev) => {
        if (!prev[errorField]) return prev
        const next = { ...prev }
        delete next[errorField]
        return next
      })
    }
    setFormError(null)
  }

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    setFieldErrors({})
    setFormError(null)

    try {
      if (editingPage) {
        await updateMutation.mutateAsync({
          id: editingPage.id,
          handle: formState.handle,
          title: formState.title,
          body: formState.body,
          published: formState.published,
        })
        toast.success(t("storePages.edit.successToast"))
      } else {
        await createMutation.mutateAsync({
          handle: formState.handle,
          title: formState.title,
          body: formState.body,
          published: formState.published,
        })
        toast.success(t("storePages.create.successToast"))
      }
      resetToCreateMode()
    } catch (error) {
      const parsed = extractStorePageErrors(error, t("storePages.errors.saveFailed"))
      setFieldErrors(parsed.fieldErrors)
      setFormError(parsed.formError)
      if (parsed.formError) {
        toast.error(parsed.formError)
      }
    }
  }

  const handleTogglePublish = async (page: StorePage) => {
    setTogglingId(page.id)
    try {
      const updated = await updateMutation.mutateAsync({
        id: page.id,
        published: !page.published,
      })
      if (editingPage?.id === page.id) {
        setEditingPage(updated)
        setFormState((prev) => ({ ...prev, published: updated.published }))
      }
      toast.success(
        updated.published
          ? t("storePages.publish.publishedToast")
          : t("storePages.publish.unpublishedToast")
      )
    } catch (error) {
      const parsed = extractStorePageErrors(error, t("storePages.errors.publishFailed"))
      toast.error(parsed.formError ?? t("storePages.errors.publishFailed"))
    } finally {
      setTogglingId(null)
    }
  }

  const handleConfirmDelete = async (page: StorePage) => {
    setDeletingId(page.id)
    try {
      await deleteMutation.mutateAsync(page.id)
      if (editingPage?.id === page.id) {
        resetToCreateMode()
      }
      setConfirmDeleteId(null)
      toast.success(t("storePages.delete.successToast"))
    } catch (error) {
      const parsed = extractStorePageErrors(error, t("storePages.errors.deleteFailed"))
      toast.error(parsed.formError ?? t("storePages.errors.deleteFailed"))
    } finally {
      setDeletingId(null)
    }
  }

  const isDirty = isEditing
    ? formState.handle !== editingPage.handle ||
      formState.title !== editingPage.title ||
      formState.body !== editingPage.body ||
      formState.published !== editingPage.published
    : formState.handle !== "" ||
      formState.title !== "" ||
      formState.body !== "" ||
      formState.published

  return (
    <SingleColumnPage widgets={{ before: [], after: [] }}>
      <div className="flex flex-col gap-y-6 pb-10">
        <div className="flex flex-wrap items-start justify-between gap-4">
          <div>
            <Heading level="h1">{t("storePages.title")}</Heading>
            <Text className="mt-1 max-w-2xl text-sm text-ui-fg-subtle">
              {t("storePages.subtitle")}
            </Text>
          </div>
          <Button
            type="button"
            variant="secondary"
            onClick={resetToCreateMode}
            disabled={isFormSubmitting}
          >
            {t("storePages.actions.newPage")}
          </Button>
        </div>

        {pagesQuery.isError && (
          <div role="alert" className="rounded-lg border border-ui-border-error bg-ui-bg-field px-4 py-3">
            <Text className="text-sm text-ui-fg-error">
              {t("storePages.errors.loadFailed")}
            </Text>
            <Button
              type="button"
              variant="secondary"
              size="small"
              className="mt-2"
              onClick={() => {
                void pagesQuery.refetch()
              }}
            >
              {t("storePages.actions.retry")}
            </Button>
          </div>
        )}

        {pagesQuery.isPending && (
          <Container>
            <Text className="text-sm text-ui-fg-subtle">{t("storePages.states.loading")}</Text>
          </Container>
        )}

        {!pagesQuery.isPending && !pagesQuery.isError && (
          <div className="grid grid-cols-1 gap-6 xl:grid-cols-[minmax(0,1.15fr)_minmax(22rem,0.85fr)]">
            <Container className="p-0 overflow-hidden">
              <div className="flex items-center justify-between border-b border-ui-border-base px-6 py-4">
                <div className="flex items-center gap-x-2.5">
                  <Heading level="h2" className="text-base">
                    {t("storePages.list.heading")}
                  </Heading>
                  <Badge size="small" color="grey">
                    {t("storePages.list.count", { count: pages.length })}
                  </Badge>
                </div>
              </div>

              {pages.length === 0 ? (
                <div className="px-6 py-10 text-center">
                  <Heading level="h3" className="text-sm">
                    {t("storePages.empty.title")}
                  </Heading>
                  <Text className="mt-1 text-sm text-ui-fg-subtle">
                    {t("storePages.empty.description")}
                  </Text>
                </div>
              ) : (
                <ul className="divide-y divide-ui-border-base">
                  {pages.map((page) => {
                    const isRowConfirmingDelete = confirmDeleteId === page.id
                    const isRowToggling = togglingId === page.id
                    const isRowDeleting = deletingId === page.id
                    const isRowEditing = editingPage?.id === page.id

                    return (
                      <li
                        key={page.id}
                        data-testid={`store-page-row-${page.id}`}
                        className={`flex flex-col gap-3 px-6 py-4 sm:flex-row sm:items-center sm:justify-between ${
                          isRowEditing ? "bg-ui-bg-subtle" : ""
                        }`}
                      >
                        <div className="min-w-0 flex-1">
                          <div className="flex flex-wrap items-center gap-2">
                            <Text weight="plus" size="small" className="text-ui-fg-base">
                              {page.title}
                            </Text>
                            <StatusBadge color={page.published ? "green" : "grey"}>
                              {page.published
                                ? t("storePages.status.published")
                                : t("storePages.status.draft")}
                            </StatusBadge>
                          </div>
                          <Text size="xsmall" className="mt-1 font-mono text-ui-fg-subtle">
                            {`/pages/${page.handle}`}
                          </Text>
                        </div>

                        <div className="flex flex-wrap items-center gap-2">
                          <Button
                            type="button"
                            size="small"
                            variant="secondary"
                            disabled={isRowToggling || isRowDeleting}
                            isLoading={isRowToggling}
                            onClick={() => {
                              void handleTogglePublish(page)
                            }}
                          >
                            {page.published
                              ? t("storePages.actions.unpublish")
                              : t("storePages.actions.publish")}
                          </Button>
                          <Button
                            type="button"
                            size="small"
                            variant="secondary"
                            disabled={isRowToggling || isRowDeleting}
                            onClick={() => handleOpenEdit(page)}
                          >
                            {t("actions.edit")}
                          </Button>

                          {isRowConfirmingDelete ? (
                            <div className="flex items-center gap-2">
                              <Text size="xsmall" className="text-ui-fg-error">
                                {t("storePages.delete.confirm", { title: page.title })}
                              </Text>
                              <Button
                                type="button"
                                size="small"
                                variant="danger"
                                disabled={isRowDeleting}
                                isLoading={isRowDeleting}
                                onClick={() => {
                                  void handleConfirmDelete(page)
                                }}
                              >
                                {t("storePages.delete.confirmAction")}
                              </Button>
                              <Button
                                type="button"
                                size="small"
                                variant="secondary"
                                disabled={isRowDeleting}
                                onClick={() => setConfirmDeleteId(null)}
                              >
                                {t("actions.cancel")}
                              </Button>
                            </div>
                          ) : (
                            <Button
                              type="button"
                              size="small"
                              variant="secondary"
                              disabled={isRowToggling || isRowDeleting}
                              onClick={() => setConfirmDeleteId(page.id)}
                            >
                              {t("actions.delete")}
                            </Button>
                          )}
                        </div>
                      </li>
                    )
                  })}
                </ul>
              )}
            </Container>

            <Container
              aria-label={
                isEditing
                  ? t("storePages.edit.heading", { title: editingPage.title })
                  : t("storePages.create.heading")
              }
            >
              <form id="store-page-form" onSubmit={handleSubmit} className="flex flex-col gap-y-5">
                <div>
                  <Heading level="h2" className="text-base">
                    {isEditing
                      ? t("storePages.edit.heading", { title: editingPage.title })
                      : t("storePages.create.heading")}
                  </Heading>
                  <Text className="mt-1 text-xs text-ui-fg-subtle">
                    {isEditing
                      ? t("storePages.edit.description")
                      : t("storePages.create.description")}
                  </Text>
                </div>

                <div className="flex flex-col gap-y-1.5" data-testid="store-page-field-title">
                  <label htmlFor="store-page-title" className="text-sm font-medium text-ui-fg-base">
                    {t("storePages.fields.title")}
                  </label>
                  <input
                    id="store-page-title"
                    type="text"
                    value={formState.title}
                    placeholder={t("storePages.fields.titlePlaceholder")}
                    onChange={(event) => updateField("title", event.currentTarget.value)}
                    aria-invalid={Boolean(fieldErrors.title)}
                    aria-describedby={fieldErrors.title ? "store-page-title-error" : undefined}
                    className="w-full rounded-md border border-ui-border-base bg-ui-bg-field px-3 py-2 text-sm text-ui-fg-base"
                  />
                  {fieldErrors.title && (
                    <p id="store-page-title-error" role="alert" className="text-xs text-ui-fg-error">
                      {fieldErrors.title}
                    </p>
                  )}
                </div>

                <div className="flex flex-col gap-y-1.5" data-testid="store-page-field-handle">
                  <label htmlFor="store-page-handle" className="text-sm font-medium text-ui-fg-base">
                    {t("storePages.fields.handle")}
                  </label>
                  <input
                    id="store-page-handle"
                    type="text"
                    value={formState.handle}
                    placeholder={t("storePages.fields.handlePlaceholder")}
                    onChange={(event) => updateField("handle", event.currentTarget.value)}
                    aria-invalid={Boolean(fieldErrors.handle)}
                    aria-describedby={
                      fieldErrors.handle ? "store-page-handle-error" : "store-page-handle-hint"
                    }
                    className="w-full rounded-md border border-ui-border-base bg-ui-bg-field px-3 py-2 font-mono text-sm text-ui-fg-base"
                  />
                  <p id="store-page-handle-hint" className="text-xs text-ui-fg-subtle">
                    {t("storePages.fields.handleHint")}
                  </p>
                  {fieldErrors.handle && (
                    <p id="store-page-handle-error" role="alert" className="text-xs text-ui-fg-error">
                      {fieldErrors.handle}
                    </p>
                  )}
                </div>

                <div className="flex flex-col gap-y-1.5" data-testid="store-page-field-body">
                  <label htmlFor="store-page-body" className="text-sm font-medium text-ui-fg-base">
                    {t("storePages.fields.body")}
                  </label>
                  <textarea
                    id="store-page-body"
                    rows={8}
                    value={formState.body}
                    placeholder={t("storePages.fields.bodyPlaceholder")}
                    onChange={(event) => updateField("body", event.currentTarget.value)}
                    aria-invalid={Boolean(fieldErrors.body)}
                    aria-describedby={fieldErrors.body ? "store-page-body-error" : undefined}
                    className="w-full resize-y rounded-md border border-ui-border-base bg-ui-bg-field px-3 py-2 text-sm text-ui-fg-base"
                  />
                  {fieldErrors.body && (
                    <p id="store-page-body-error" role="alert" className="text-xs text-ui-fg-error">
                      {fieldErrors.body}
                    </p>
                  )}
                </div>

                <div className="flex items-start gap-x-2.5">
                  <input
                    id="store-page-published"
                    type="checkbox"
                    checked={formState.published}
                    onChange={(event) => updateField("published", event.currentTarget.checked)}
                    className="mt-0.5 h-4 w-4 rounded border-ui-border-strong text-ui-fg-interactive"
                  />
                  <div className="flex flex-col">
                    <label
                      htmlFor="store-page-published"
                      className="text-sm font-medium text-ui-fg-base"
                    >
                      {t("storePages.fields.published")}
                    </label>
                    <Text size="xsmall" className="text-ui-fg-subtle">
                      {t("storePages.fields.publishedHint")}
                    </Text>
                  </div>
                </div>

                {formError && (
                  <div
                    role="alert"
                    className="rounded-lg border border-ui-border-error bg-ui-bg-field px-4 py-3"
                  >
                    <Text className="text-sm text-ui-fg-error">{formError}</Text>
                  </div>
                )}

                <div className="flex items-center justify-end gap-2 border-t border-ui-border-base pt-4">
                  {(isEditing || isDirty) && (
                    <Button
                      type="button"
                      variant="secondary"
                      disabled={isFormSubmitting}
                      onClick={resetToCreateMode}
                    >
                      {t("actions.cancel")}
                    </Button>
                  )}
                  <Button type="submit" disabled={isFormSubmitting} isLoading={isFormSubmitting}>
                    {isEditing
                      ? t("storePages.edit.submit")
                      : t("storePages.create.submit")}
                  </Button>
                </div>
              </form>
            </Container>
          </div>
        )}
      </div>
    </SingleColumnPage>
  )
}
