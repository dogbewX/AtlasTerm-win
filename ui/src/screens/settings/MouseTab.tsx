import { useSettingsStore } from "../../store/settingsStore";
import type {
  AppClipboardWrite,
  ClipboardTarget,
  MousePreferencesConfig,
  RightClickAction,
} from "../../store/settingsTypes";
import { Select, SettingRow, SettingsGroup, Toggle } from "./controls";

const COPY_OPTIONS: { value: ClipboardTarget; label: string }[] = [
  { value: "off", label: "Off" },
  { value: "selectionBuffer", label: "To selection buffer" },
  { value: "clipboard", label: "To clipboard" },
];

const MIDDLE_OPTIONS: { value: ClipboardTarget; label: string }[] = [
  { value: "off", label: "Nothing" },
  { value: "selectionBuffer", label: "Selection buffer" },
  { value: "clipboard", label: "Clipboard" },
];

const RIGHT_OPTIONS: { value: RightClickAction; label: string }[] = [
  { value: "contextMenu", label: "Shows menu" },
  { value: "paste", label: "Pastes clipboard" },
];

const OSC52_OPTIONS: { value: AppClipboardWrite; label: string }[] = [
  { value: "ask", label: "Ask" },
  { value: "always", label: "Always" },
  { value: "never", label: "Never" },
];

export function MouseTab() {
  const mouse = useSettingsStore((s) => s.config.mouse);
  const updateConfig = useSettingsStore((s) => s.updateConfig);
  const set = (patch: Partial<MousePreferencesConfig>) => void updateConfig({ mouse: patch });

  return (
    <div className="atlas-settings-tab">
      <SettingsGroup title="Mouse">
        <SettingRow
          label="Send mouse events to applications"
          caption="Hold Shift to select text while an app is using the mouse."
        >
          <Toggle
            label="Send mouse events to applications"
            checked={mouse.report_mouse_to_apps}
            onChange={(v) => set({ report_mouse_to_apps: v })}
          />
        </SettingRow>
        <SettingRow
          label="Copy when text is selected"
          caption="The selection buffer is separate from the clipboard; Ctrl+Shift+C still copies to the clipboard."
        >
          <Select
            label="Copy when text is selected"
            value={mouse.copy_on_select}
            options={COPY_OPTIONS}
            onChange={(v) => set({ copy_on_select: v })}
          />
        </SettingRow>
        <SettingRow label="Middle-click pastes">
          <Select
            label="Middle-click pastes"
            value={mouse.middle_click_paste}
            options={MIDDLE_OPTIONS}
            onChange={(v) => set({ middle_click_paste: v })}
          />
        </SettingRow>
        <SettingRow label="Right-click">
          <Select
            label="Right-click"
            value={mouse.right_click}
            options={RIGHT_OPTIONS}
            onChange={(v) => set({ right_click: v })}
          />
        </SettingRow>
      </SettingsGroup>
      <SettingsGroup title="Clipboard">
        <SettingRow label="Apps may write the clipboard (OSC 52)">
          <Select
            label="Apps may write the clipboard (OSC 52)"
            value={mouse.allow_app_clipboard_write}
            options={OSC52_OPTIONS}
            onChange={(v) => set({ allow_app_clipboard_write: v })}
          />
        </SettingRow>
        <SettingRow label="Warn before pasting multiple lines">
          <Toggle
            label="Warn before pasting multiple lines"
            checked={mouse.warn_on_multiline_paste}
            onChange={(v) => set({ warn_on_multiline_paste: v })}
          />
        </SettingRow>
      </SettingsGroup>
    </div>
  );
}
