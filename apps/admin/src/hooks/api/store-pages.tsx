import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { sdk } from "../../lib/client"

export interface StorePage {
  id: string
  handle: string
  title: string
  body: string
  published: boolean
  created_at: string
  updated_at: string
}

export interface StorePageListResponse {
  store_pages: StorePage[]
  count: number
  offset: number
  limit: number
}

export interface StorePageResponse {
  store_page: StorePage
}

export interface StorePageDeleteResponse {
  id: string
  object: "store_page"
  deleted: boolean
}

export interface ListStorePagesParams {
  limit?: number
  offset?: number
}

export interface CreateStorePagePayload {
  handle: string
  title: string
  body: string
  published: boolean
}

export interface UpdateStorePagePayload {
  id: string
  handle?: string
  title?: string
  body?: string
  published?: boolean
}

export const STORE_PAGES_QUERY_KEY = "store-pages" as const

export const useStorePages = (query?: ListStorePagesParams) => {
  return useQuery({
    queryKey: query ? [STORE_PAGES_QUERY_KEY, query] : [STORE_PAGES_QUERY_KEY],
    queryFn: () =>
      sdk.client.fetch<StorePageListResponse>("/admin/store-pages", {
        method: "GET",
        ...(query ? { query } : {}),
      }),
  })
}

export const useCreateStorePage = () => {
  const queryClient = useQueryClient()

  return useMutation({
    mutationFn: async (payload: CreateStorePagePayload) => {
      const res = await sdk.client.fetch<StorePageResponse>(
        "/admin/store-pages",
        {
          method: "POST",
          body: payload,
        }
      )
      return res.store_page
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: [STORE_PAGES_QUERY_KEY] })
    },
  })
}

export const useUpdateStorePage = () => {
  const queryClient = useQueryClient()

  return useMutation({
    mutationFn: async ({ id, ...body }: UpdateStorePagePayload) => {
      const res = await sdk.client.fetch<StorePageResponse>(
        `/admin/store-pages/${id}`,
        {
          method: "POST",
          body,
        }
      )
      return res.store_page
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: [STORE_PAGES_QUERY_KEY] })
    },
  })
}

export const useDeleteStorePage = () => {
  const queryClient = useQueryClient()

  return useMutation({
    mutationFn: async (id: string) => {
      return sdk.client.fetch<StorePageDeleteResponse>(
        `/admin/store-pages/${id}`,
        {
          method: "DELETE",
        }
      )
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: [STORE_PAGES_QUERY_KEY] })
    },
  })
}
