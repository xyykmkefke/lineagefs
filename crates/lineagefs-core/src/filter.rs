use std::path::Path;

/// Hard-coded engineering noise directories. They are pruned before traversal
/// and before watch registration, so they never enter the graph database.
pub const IGNORED_DIRS: &[&str] = &[
    ".git",
    ".svn",
    ".hg",
    "node_modules",
    "target",
    "dist",
    "build",
    "__pycache__",
    ".venv",
    "venv",
    ".cache",
    ".Trash",
    "$RECYCLE.BIN",
    ".lineage_archive",
    ".lineagefs",
    "System Volume Information",
    ".idea",
    ".vscode",
    ".next",
    ".nuxt",
    ".turbo",
    ".parcel-cache",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    "coverage",
    ".gradle",
    ".dart_tool",
    "Pods",
    ".terraform",
];

pub fn is_ignored_dir_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    IGNORED_DIRS
        .iter()
        .any(|d| d.eq_ignore_ascii_case(name) || d.to_ascii_lowercase() == lower)
}

pub fn is_ignored_file_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower == ".ds_store" || lower == "thumbs.db" || lower == "desktop.ini" {
        return true;
    }
    if name.starts_with("~$") {
        return true;
    }
    if lower.ends_with(".tmp") || lower.ends_with(".swp") || lower.ends_with(".swo") {
        return true;
    }
    if lower.ends_with(".crdownload") || lower.ends_with(".part") || lower.ends_with(".download") {
        return true;
    }
    false
}

pub fn should_ignore_path(path: &Path) -> bool {
    for comp in path.components() {
        let s = comp.as_os_str().to_string_lossy();
        if is_ignored_dir_name(&s) {
            return true;
        }
    }
    if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
        if is_ignored_file_name(name) {
            return true;
        }
    }
    false
}

pub fn should_ignore_dir(path: &Path) -> bool {
    path.file_name()
        .and_then(|s| s.to_str())
        .map(is_ignored_dir_name)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_engineering_noise() {
        assert!(should_ignore_path(Path::new("/proj/node_modules/pkg/index.js")));
        assert!(should_ignore_path(Path::new("C:/proj/target/debug/app.exe")));
        assert!(should_ignore_path(Path::new("C:/proj/~$report.docx")));
        assert!(should_ignore_path(Path::new("C:/proj/.DS_Store")));
        assert!(!should_ignore_path(Path::new("C:/proj/src/main.rs")));
        assert!(!should_ignore_path(Path::new("C:/proj/report_v2.docx")));
    }
}
