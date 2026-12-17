/**
 * Terminal mouse preferences and private selection buffer (Spec 25).
 */

export type CopyOnSelectMode = "off" | "selectionBuffer" | "clipboard";
export type PasteSourceMode = "off" | "selectionBuffer" | "clipboard";
export type RightClickMode = "contextMenu" | "paste";
export type AppClipboardWriteMode = "ask" | "always" | "never";

export interface MousePreferences {
  reportMouseToApps: boolean;
  copyOnSelect: CopyOnSelectMode;
  middleClickPaste: PasteSourceMode;
  rightClick: RightClickMode;
  allowAppClipboardWrite: AppClipboardWriteMode;
  warnOnMultilinePaste: boolean;
}

export const DEFAULT_MOUSE_PREFERENCES: MousePreferences = {
  reportMouseToApps: true,
  copyOnSelect: "selectionBuffer",
  middleClickPaste: "selectionBuffer",
  rightClick: "contextMenu",
  allowAppClipboardWrite: "ask",
  warnOnMultilinePaste: true,
};

/**
 * Process-wide selection buffer kept separate from the Windows clipboard so
 * dragging across output never clobbers explicit Ctrl+Shift+C copies.
 */
class SelectionBuffer {
  private value = "";

  write(text: string): void {
    if (text.length > 0) {
      this.value = text;
    }
  }

  read(): string {
    return this.value;
  }

  hasText(): boolean {
    return this.value.length > 0;
  }
}

export const selectionBuffer = new SelectionBuffer();
