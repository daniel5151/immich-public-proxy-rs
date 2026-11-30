import type { SafeAsset } from './types/generated/SafeAsset';

export interface DateGroup {
  label: string;
  items: { globalIndex: number; asset: SafeAsset }[];
}

export interface UploadStatusController {
  sessionToken: string;
  add: (id: string) => void;
  done: () => void;
  close: () => void;
}
