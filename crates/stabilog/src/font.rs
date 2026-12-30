//! The window draws its text with a font the system already has (the one
//! fontconfig picks for sans-serif), so stabiLog bundles no text font. Its
//! icons come from the Phosphor icon font (see THIRD-PARTY-NOTICES.md).

use std::path::PathBuf;
use std::process::Command;

pub fn system_font() -> Result<Vec<u8>, String> {
    let mut candidates = Vec::new();
    if let Ok(out) = Command::new("fc-match")
        .args(["-f", "%{file}", "sans-serif:style=Regular"])
        .output()
    {
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !path.is_empty() {
            candidates.push(PathBuf::from(path));
        }
    }
    candidates.extend(
        [
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/google-noto/NotoSans-Regular.ttf",
        ]
        .map(PathBuf::from),
    );
    candidates
        .iter()
        // egui reads TrueType and OpenType files, not fontconfig's other formats.
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| matches!(e, "ttf" | "otf" | "TTF" | "OTF"))
        })
        .find_map(|p| std::fs::read(p).ok())
        .ok_or_else(|| {
            "no system font found to draw the window with (install fonts-dejavu or fonts-noto)."
                .into()
        })
}
