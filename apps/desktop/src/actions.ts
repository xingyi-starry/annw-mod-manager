import type { InstalledMod, ModVersion, RemoteMod } from "./api";

// The backend orders verified versions and decides whether an installed version has an update.
export function defaultVersion(mod: RemoteMod): ModVersion | undefined {
  return (
    mod.versions.find((version) => version.channel === "stable") ??
    mod.versions[0]
  );
}

export function availableAction(mod: RemoteMod, installed?: InstalledMod) {
  const version = installed
    ? mod.versions.find(
        (version) => version.version === installed.latestVersion,
      )
    : defaultVersion(mod);
  return version
    ? {
        modId: mod.id,
        version: version.version,
        kind: installed ? ("update" as const) : ("install" as const),
      }
    : undefined;
}
