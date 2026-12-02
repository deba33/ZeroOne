//! App asset source: GPUI Kit's default icon set plus the extra Lucide icons
//! ZeroOne uses. `gpui_kit::assets::Assets` only bundles a default subset;
//! an icon outside it renders as blank space, so every extra one is listed here.

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
        BellPlus,
        CalendarSync,
        ChartColumn,
        Clock,
        Download,
        Eye,
        EyeOff,
        FileLock,
        FileText,
        Link,
        Lock,
        Pencil,
        Repeat,
        RotateCcw,
        SkipForward,
        Timer,
        Trash,
        TriangleAlert,
        Upload,
        X
    ]
);

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use super::AppAssets;
    use gpui_kit::AssetSource as _;

    /// Every `IconName::X` written in `src/` must actually load, otherwise it
    /// silently draws nothing at runtime.
    #[test]
    fn every_icon_used_in_source_is_bundled() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut names = std::collections::BTreeSet::new();
        let mut stack = vec![src];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    for part in text.split("IconName::").skip(1) {
                        let name: String = part.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
                        if name.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
                            names.insert(name);
                        }
                    }
                }
            }
        }
        assert!(!names.is_empty());
        let missing: Vec<String> = names
            .iter()
            .filter(|name| {
                let kebab = name.chars().enumerate().fold(String::new(), |mut s, (i, c)| {
                    if i > 0
                        && (c.is_ascii_uppercase()
                            || (c.is_ascii_digit() && !s.ends_with(|p: char| p.is_ascii_digit())))
                    {
                        s.push('-');
                    }
                    s.push(c.to_ascii_lowercase());
                    s
                });
                !matches!(AppAssets.load(&format!("icons/{kebab}.svg")), Ok(Some(_)))
            })
            .cloned()
            .collect();
        assert!(missing.is_empty(), "icons used but not bundled (add them to ExtraIcons): {missing:?}");
    }
}
