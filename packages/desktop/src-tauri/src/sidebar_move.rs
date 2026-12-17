use std::fs;
use std::path::Path;
use crate::filesystem::is_same_path;
use crate::i18n::t;

pub fn sidebar_move_reason_message(reason: &str) -> String {
    match reason {
        "invalidTarget" => t("sideBar.move.invalidTarget"),
        "crossDevice" => t("sideBar.move.crossDevice"),
        "conflict" => t("sideBar.move.conflict"),
        "missing" => t("sideBar.move.missing"),
        "permission" => t("sideBar.move.permission"),
        "openElsewhere" => t("sideBar.move.openElsewhere"),
        "destinationOpen" => t("sideBar.move.destinationOpen"),
        other => other.to_string(),
    }
}

pub fn rename_file_or_dir(src_path: &Path, new_path: &Path, replace: bool) -> Result<(), String> {
    let same_target = is_same_path(
        &src_path.to_string_lossy(),
        &new_path.to_string_lossy(),
    );
    if !same_target && fs::symlink_metadata(new_path).is_ok() {
        if !replace {
            return Err(sidebar_move_reason_message("conflict"));
        }
        if new_path.is_dir() {
            fs::remove_dir_all(new_path).map_err(|e| e.to_string())?;
        } else {
            fs::remove_file(new_path).map_err(|e| e.to_string())?;
        }
    }
    fs::rename(src_path, new_path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rename_file_or_dir_respects_replace_flag() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("src.md");
        let dst = temp.path().join("dst.md");
        fs::write(&src, b"new content").unwrap();
        fs::write(&dst, b"old content").unwrap();

        let err = rename_file_or_dir(&src, &dst, false).unwrap_err();
        assert_eq!(err, sidebar_move_reason_message("conflict"));
        assert!(src.exists());
        assert_eq!(fs::read(&dst).unwrap(), b"old content");

        rename_file_or_dir(&src, &dst, true).unwrap();
        assert!(!src.exists());
        assert_eq!(fs::read(&dst).unwrap(), b"new content");
    }
}
