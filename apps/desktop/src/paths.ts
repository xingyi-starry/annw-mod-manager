/** Format filesystem paths for display without changing backend path values. */
export function displayPath(path: string): string {
  return path
    .replace(/^\\\\\?\\([a-z]:[\\/])/i, "$1")
    .replace(/^\\\\\?\\UNC\\/i, "\\\\");
}
