import type { IntegrationStatus } from "../store/integrationTypes";

export interface IntegrationOfferRow {
  kind: string;
  displayName: string;
  configPath: string | null;
  note: string | null;
}

/** Kinds checked when the offer opens: those whose CLI was found. */
export function initialTicked(offer: readonly IntegrationStatus[]): string[] {
  return offer.filter((status) => Boolean(status.cliPath)).map((status) => status.kind);
}

/** One display row per offered kind; the name comes from the manifest, else the kind. */
export function offerRows(
  offer: readonly IntegrationStatus[],
  manifests: readonly { id: string; displayName?: string | null }[],
): IntegrationOfferRow[] {
  return offer.map((status) => {
    const name = manifests.find((manifest) => manifest.id === status.kind)?.displayName?.trim();
    return {
      kind: status.kind,
      displayName: name || status.kind,
      configPath: status.configPath,
      note: status.note,
    };
  });
}

/** The ticked kinds, in offer order. */
export function kindsToInstall(
  offer: readonly IntegrationStatus[],
  ticked: Iterable<string>,
): string[] {
  const set = new Set(ticked);
  return offer.map((status) => status.kind).filter((kind) => set.has(kind));
}
