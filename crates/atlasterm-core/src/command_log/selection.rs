//! Turns a terminal text selection into a clean saved command (spec 29 §C).

pub const PROMPT_MARKERS: [&str; 4] = ["$ ", "% ", "> ", "❯ "];
pub const DEFAULT_NAME_LENGTH: usize = 32;

pub struct SelectionToCommand;

impl SelectionToCommand {
    /// Strips any leading prompt marker from the first line (including PowerShell `PS C:\...> `)
    /// and trims trailing whitespace per line and overall while preserving multi-line bodies.
    pub fn strip(selection: &str) -> String {
        let mut lines: Vec<String> = selection
            .split('\n')
            .map(|line| {
                let line = line.strip_suffix('\r').unwrap_or(line);
                line.trim_end().to_string()
            })
            .collect();

        if let Some(first) = lines.first_mut() {
            if let Some(cut) = last_marker_end(first) {
                *first = first[cut..].to_string();
            }
        }

        lines.join("\n").trim_end().to_string()
    }

    /// Generates a default saved-command name from the first non-empty line (max 32 chars).
    pub fn default_name(text: &str) -> String {
        let first_line = text
            .split('\n')
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("");
        first_line
            .chars()
            .take(DEFAULT_NAME_LENGTH)
            .collect::<String>()
            .trim_end()
            .to_string()
    }
}

fn last_marker_end(line: &str) -> Option<usize> {
    PROMPT_MARKERS
        .iter()
        .filter_map(|marker| line.rfind(marker).map(|idx| idx + marker.len()))
        .max()
}
