import { create } from "zustand";
import type { Collection } from "@/api/config";
import {
  getAll as fetchAllCollections,
  create as createCollectionApi,
  rename as renameCollectionApi,
  remove as removeCollectionApi,
  reorderCollections as reorderCollectionsApi,
  createSmart as createSmartApi,
  updateSmart as updateSmartApi,
  createTagCollection as createTagCollectionApi,
  deleteTagCollection as deleteTagCollectionApi,
} from "@/api/collection";

export type { Collection } from "@/api/config";

interface CollectionState {
  collections: Collection[];
  fetchCollections: () => Promise<void>;
  createCollection: (name: string) => Promise<void>;
  renameCollection: (id: number, name: string) => Promise<void>;
  deleteCollection: (id: number) => Promise<void>;
  reorderCollections: (ids: number[]) => Promise<void>;
  createSmartCollection: (name: string, ruleJson: string) => Promise<void>;
  createTagCollection: (name: string) => Promise<void>;
  deleteTagCollection: (id: number) => Promise<void>;
  updateSmartCollection: (id: number, ruleJson: string, name?: string | null) => Promise<void>;
}

export const useCollectionStore = create<CollectionState>((set) => ({
  collections: [],

  fetchCollections: async () => {
    const list = await fetchAllCollections();
    set({ collections: list });
  },

  createCollection: async (name: string) => {
    await createCollectionApi(name);
  },

  renameCollection: async (id: number, name: string) => {
    await renameCollectionApi(id, name);
  },

  deleteCollection: async (id: number) => {
    await removeCollectionApi(id);
  },

  reorderCollections: async (ids: number[]) => {
    await reorderCollectionsApi(ids);
  },

  createSmartCollection: async (name: string, ruleJson: string) => {
    // 错误交由 invoke 层 toast，并向上抛出让对话框保持打开
    await createSmartApi(name, ruleJson);
  },

  updateSmartCollection: async (id: number, ruleJson: string, name?: string | null) => {
    await updateSmartApi(id, ruleJson, name);
  },

  createTagCollection: async (name: string) => {
    await createTagCollectionApi(name);
  },

  deleteTagCollection: async (id: number) => {
    await deleteTagCollectionApi(id);
  },
}));
