import { SHORTCUTS } from "../../keys/shortcuts";
import { SettingsGroup } from "./controls";

export function ShortcutsTab() {
  return (
    <div className="atlas-settings-tab">
      <SettingsGroup title="Keyboard shortcuts">
        <table className="atlas-settings-table">
          <thead>
            <tr>
              <th>Action</th>
              <th>Shortcut</th>
            </tr>
          </thead>
          <tbody>
            {SHORTCUTS.map((row) => (
              <tr key={row.action}>
                <td>{row.action}</td>
                <td className="atlas-settings-mono">{row.keys}</td>
              </tr>
            ))}
          </tbody>
        </table>
        <div className="atlas-settings-note">Shortcuts cannot be changed.</div>
      </SettingsGroup>
    </div>
  );
}
