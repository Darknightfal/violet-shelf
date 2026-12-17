export type Drive = { mount: string; available: number; total: number; };

export function capacity(bytes: number) {
  if (bytes === 0) return "0 GiB";
  const gib = bytes / 1024 ** 3;
  if (gib >= 1024) return (gib / 1024).toFixed(2) + " TiB";
  if (gib >= 0.1) return gib.toFixed(1) + " GiB";
  if (bytes >= 1024 ** 2) return (bytes / 1024 ** 2).toFixed(1) + " MiB";
  return bytes >= 1024 ? (bytes / 1024).toFixed(1) + " KiB" : bytes + " B";
}
