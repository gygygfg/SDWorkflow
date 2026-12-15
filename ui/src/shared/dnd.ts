/**
 * 判断一次 drag 是不是“从资源管理器拖文件进来”。
 *
 * WebView2 里外部文件拖放的 dataTransfer 很不可靠：有时没有 `Files`，
 * 有时整个 dataTransfer 是 null。应用内拖素材会带 `application/x-sdw-internal`
 * 或 `text/asset-id`，据此排除；其余拿不到格式的一律按文件拖放处理。
 */
export function isExternalFileDrag(dataTransfer: DataTransfer | null): boolean {
  if (!dataTransfer) return true;
  const types = Array.from(dataTransfer.types ?? []);
  if (types.includes('application/x-sdw-internal')) return false;
  if (types.includes('text/asset-id')) return false;
  if (types.includes('Files')) return true;
  if ((dataTransfer.files?.length ?? 0) > 0) return true;
  if (Array.from(dataTransfer.items ?? []).some((item) => item?.kind === 'file')) {
    return true;
  }
  // 外部拖放可能完全不给格式；不能因此直接 return，否则松手没有 drop。
  return types.length === 0;
}

/** 从 dataTransfer 里尽量取文件；WebView2 有时只给 items。 */
export function filesFromDataTransfer(dataTransfer: DataTransfer | null): File[] {
  if (!dataTransfer) return [];
  const files = Array.from(dataTransfer.files ?? []);
  if (files.length > 0) return files;
  const out: File[] = [];
  for (const item of Array.from(dataTransfer.items ?? [])) {
    if (item?.kind !== 'file') continue;
    const file = item.getAsFile();
    if (file) out.push(file);
  }
  return out;
}
