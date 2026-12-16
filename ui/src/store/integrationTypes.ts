// TS mirrors of the Rust integration types (crates/atlasterm-core/src/integrations,
// crates/atlasterm-win/src/path_install.rs, crates/atlasterm-app/src/integration_commands.rs).

export type IntegrationMechanism = "hook" | "none";

export interface IntegrationStatus {
  kind: string;
  mechanism: IntegrationMechanism;
  installed: boolean;
  version: number | null;
  configPath: string | null;
  cliPath: string | null;
  note: string | null;
}

export interface IntegrationActionResult {
  kind: string;
  ok: boolean;
  message: string;
}

export interface AtlasPathStatus {
  binaryPath: string;
  binaryInstalled: boolean;
  onPath: boolean;
  bundledCli: string | null;
  upToDate: boolean;
}
