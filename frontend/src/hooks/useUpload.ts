import { useState, useRef, useEffect, useCallback } from 'react';
import type { SafeAsset } from '../types/generated/SafeAsset';
import type { UploadSuccessResponse } from '../types/generated/UploadSuccessResponse';
import { startStatusStream } from '../lib/uploadStatus';
import { getUploaderNameError } from '../lib/validation';

const UPLOAD_CONCURRENCY = 3;

interface UseUploadArgs {
  realKey: string;
  allowUpload: boolean;
  onAssetReady: (asset: SafeAsset) => void;
}

export interface UploadToastStatus {
  type: 'success' | 'partial' | 'failed';
  message: string;
}

/**
 * Upload subsystem:
 * - Concurrent uploads (3 workers) with continue-on-error and retry-failed
 * - Cancellable via AbortController
 * - `beforeunload` warning while uploads are in flight
 * - Live SSE streaming + processing counter
 * - Client-side uploader name validation matching the Rust backend
 */
export function useUpload({ realKey, allowUpload, onAssetReady }: UseUploadArgs) {
  const [isUploading, setIsUploading] = useState(false);
  const [uploadProgress, setUploadProgress] = useState({ completed: 0, total: 0 });
  const [processingCount, setProcessingCount] = useState(0);
  const [uploadStatus, setUploadStatus] = useState<UploadToastStatus | null>(null);
  const [failedFiles, setFailedFiles] = useState<File[]>([]);
  const [isDragOver, setIsDragOver] = useState(false);
  const dragCounterRef = useRef(0);

  const [showNameModal, setShowNameModal] = useState(false);
  const [uploaderName, setUploaderName] = useState(
    () => localStorage.getItem('uploader_name') || '',
  );

  const fileInputRef = useRef<HTMLInputElement>(null);
  const pendingDropFilesRef = useRef<File[] | null>(null);
  const abortControllerRef = useRef<AbortController | null>(null);

  // Warn user before accidentally closing/reloading the tab during active uploads.
  useEffect(() => {
    if (!isUploading) return;
    const onBeforeUnload = (e: BeforeUnloadEvent) => {
      e.preventDefault();
      e.returnValue = '';
    };
    window.addEventListener('beforeunload', onBeforeUnload);
    return () => window.removeEventListener('beforeunload', onBeforeUnload);
  }, [isUploading]);

  // Auto-dismiss success toast (keep partial/failed toasts visible longer or until dismissed/retried).
  useEffect(() => {
    if (!uploadStatus || isUploading || processingCount > 0) return;
    if (uploadStatus.type !== 'success') return;
    const timer = setTimeout(() => setUploadStatus(null), 4000);
    return () => clearTimeout(timer);
  }, [uploadStatus, isUploading, processingCount]);

  const dismissUploadStatus = useCallback(() => {
    setUploadStatus(null);
    setFailedFiles([]);
  }, []);

  const cancelUpload = useCallback(() => {
    abortControllerRef.current?.abort();
  }, []);

  const uploadFiles = useCallback(
    async (files: File[], explicitName?: string) => {
      if (files.length === 0) return;

      const resolvedName = (
        explicitName ??
        localStorage.getItem('uploader_name') ??
        uploaderName
      ).trim();
      const nameErr = getUploaderNameError(resolvedName);
      if (nameErr) {
        pendingDropFilesRef.current = files;
        setUploaderName(resolvedName);
        setShowNameModal(true);
        return;
      }

      const count = files.length;
      const controller = new AbortController();
      abortControllerRef.current = controller;

      setIsUploading(true);
      setUploadProgress({ completed: 0, total: count });
      setProcessingCount(0);
      setUploadStatus(null);
      setFailedFiles([]);

      const encodedName = encodeURIComponent(resolvedName);
      const pendingIds = new Set<string>();

      const poller = startStatusStream(realKey, {
        onAssetReady: (asset) => {
          pendingIds.delete(asset.id);
          setProcessingCount(pendingIds.size);
          onAssetReady(asset);
        },
        onAssetErrored: (id) => {
          pendingIds.delete(id);
          setProcessingCount(pendingIds.size);
        },
        onDone: () => {
          pendingIds.clear();
          setProcessingCount(0);
        },
      });

      const uploadUrl = `/share/${realKey}/upload?session=${encodeURIComponent(poller.sessionToken)}`;

      const failed: File[] = [];
      let succeeded = 0;
      let nextIndex = 0;

      const worker = async () => {
        while (!controller.signal.aborted) {
          const idx = nextIndex++;
          if (idx >= count) break;
          const file = files[idx];
          const fileDate = new Date(file.lastModified).toISOString();

          const formData = new FormData();
          // Append small metadata fields before assetData so the proxy validates
          // all metadata fields before streaming the payload to Immich.
          formData.append('deviceAssetId', file.name);
          formData.append('deviceId', 'immich-public-proxy');
          formData.append('fileCreatedAt', fileDate);
          formData.append('fileModifiedAt', fileDate);
          formData.append('assetData', file, file.name);

          try {
            const res = await fetch(uploadUrl, {
              method: 'POST',
              body: formData,
              signal: controller.signal,
              headers: { 'x-uploader-name': encodedName },
            });
            if (!res.ok) {
              failed.push(file);
            } else {
              const uploadResult: UploadSuccessResponse = await res.json();
              pendingIds.add(uploadResult.id);
              setProcessingCount(pendingIds.size);
              poller.add(uploadResult.id);
              succeeded++;
            }
          } catch (err) {
            if (err instanceof DOMException && err.name === 'AbortError') {
              break;
            }
            failed.push(file);
          } finally {
            if (!controller.signal.aborted) {
              setUploadProgress((p) => ({ ...p, completed: p.completed + 1 }));
            }
          }
        }
      };

      const workerCount = Math.min(UPLOAD_CONCURRENCY, count);
      await Promise.all(Array.from({ length: workerCount }, () => worker()));

      poller.done();
      abortControllerRef.current = null;
      setIsUploading(false);

      if (controller.signal.aborted) {
        setUploadStatus({
          type: 'partial',
          message:
            succeeded > 0
              ? `Upload cancelled (${succeeded} uploaded)`
              : 'Upload cancelled',
        });
      } else if (failed.length === 0) {
        setUploadStatus({
          type: 'success',
          message:
            count === 1 ? 'Uploaded 1 file' : `Uploaded ${count} files`,
        });
      } else if (succeeded > 0) {
        setFailedFiles(failed);
        setUploadStatus({
          type: 'partial',
          message: `Uploaded ${succeeded}/${count} (${failed.length} failed)`,
        });
      } else {
        setFailedFiles(failed);
        setUploadStatus({
          type: 'failed',
          message:
            failed.length === 1
              ? `Failed to upload ${failed[0].name}`
              : `Failed to upload ${failed.length} files`,
        });
      }
    },
    [realKey, uploaderName, onAssetReady],
  );

  const retryFailed = useCallback(() => {
    if (failedFiles.length === 0 || isUploading) return;
    const toRetry = [...failedFiles];
    void uploadFiles(toRetry);
  }, [failedFiles, isUploading, uploadFiles]);

  const triggerFileInput = () => {
    const name = (localStorage.getItem('uploader_name') || '').trim();
    if (getUploaderNameError(name)) {
      setUploaderName(name);
      setShowNameModal(true);
    } else {
      fileInputRef.current?.click();
    }
  };

  const handleCancelNameModal = () => {
    setShowNameModal(false);
    setUploaderName(localStorage.getItem('uploader_name') || '');
    pendingDropFilesRef.current = null;
  };

  const onConfirmName = (e: React.FormEvent) => {
    e.preventDefault();
    const name = uploaderName.trim();
    if (getUploaderNameError(name)) return;
    localStorage.setItem('uploader_name', name);
    setShowNameModal(false);
    const pending = pendingDropFilesRef.current;
    if (pending && pending.length > 0) {
      pendingDropFilesRef.current = null;
      void uploadFiles(pending, name);
    } else {
      setTimeout(() => {
        fileInputRef.current?.click();
      }, 50);
    }
  };

  const onFileChange = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const filesList = e.target.files;
    if (!filesList || filesList.length === 0) return;
    const files = Array.from(filesList);
    e.target.value = '';
    await uploadFiles(files);
  };

  const onDragEnter = (e: React.DragEvent) => {
    e.preventDefault();
    e.stopPropagation();
    if (!allowUpload) return;
    dragCounterRef.current++;
    if (e.dataTransfer.types.includes('Files')) {
      setIsDragOver(true);
    }
  };

  const onDragLeave = (e: React.DragEvent) => {
    e.preventDefault();
    e.stopPropagation();
    dragCounterRef.current = Math.max(0, dragCounterRef.current - 1);
    if (dragCounterRef.current === 0) {
      setIsDragOver(false);
    }
  };

  const onDragOver = (e: React.DragEvent) => {
    e.preventDefault();
    e.stopPropagation();
  };

  const onDrop = (e: React.DragEvent) => {
    e.preventDefault();
    e.stopPropagation();
    setIsDragOver(false);
    dragCounterRef.current = 0;
    if (!allowUpload || isUploading) return;
    const files = Array.from(e.dataTransfer.files);
    if (files.length === 0) return;
    const name = (localStorage.getItem('uploader_name') || '').trim();
    if (getUploaderNameError(name)) {
      pendingDropFilesRef.current = files;
      setUploaderName(name);
      setShowNameModal(true);
      return;
    }
    void uploadFiles(files, name);
  };

  return {
    isUploading,
    uploadProgress,
    processingCount,
    uploadStatus,
    failedCount: failedFiles.length,
    isDragOver,
    showNameModal,
    uploaderName,
    setUploaderName,
    fileInputRef,
    triggerFileInput,
    handleCancelNameModal,
    onConfirmName,
    onFileChange,
    onDragEnter,
    onDragLeave,
    onDragOver,
    onDrop,
    cancelUpload,
    retryFailed,
    dismissUploadStatus,
  };
}
