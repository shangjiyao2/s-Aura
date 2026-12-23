use std::fs;
use std::io::Write;
use std::path::Path;

use serde::{de::DeserializeOwned, Serialize};

/// 读取 JSON 配置：主文件损坏时回退 .bak，再回退默认值（需求 R3）。
pub fn load_or<T, F>(path: &Path, default: F) -> T
where
    T: DeserializeOwned,
    F: FnOnce() -> T,
{
    if let Some(v) = read_json(path) {
        return v;
    }
    let bak = bak_path(path);
    if let Some(v) = read_json(&bak) {
        tracing::warn!(file = %path.display(), "config corrupted, recovered from .bak");
        return v;
    }
    default()
}

/// 先持久化候选与备份，再原子替换主文件；失败时保留原权威文件。
pub fn atomic_save<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    save_with_commit(path, value, replace_file)
}

fn save_with_commit<T: Serialize>(
    path: &Path,
    value: &T,
    commit: impl Fn(&Path, &Path) -> Result<(), String>,
) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    serde_json::from_slice::<serde_json::Value>(&json).map_err(|e| e.to_string())?;
    let suffix = uuid::Uuid::new_v4();
    let tmp = path.with_extension(format!("json.{suffix}.tmp"));
    let backup_tmp = path.with_extension(format!("json.{suffix}.bak.tmp"));
    let result = (|| {
        write_durable(&tmp, &json)?;
        if path.exists() {
            let previous = fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
            // 损坏主文件不应覆盖仍可恢复的有效备份。
            if serde_json::from_slice::<serde_json::Value>(&previous).is_ok() {
                write_durable(&backup_tmp, &previous)?;
                let verified = fs::read(&backup_tmp).map_err(|e| e.to_string())?;
                if verified != previous {
                    return Err("configuration backup verification failed".into());
                }
                commit(&backup_tmp, &bak_path(path))?;
            }
        }
        commit(&tmp, path)
    })();
    // 仅清理本次生成的独占临时文件，不能移除主文件或备份。
    let _ = fs::remove_file(&tmp);
    let _ = fs::remove_file(&backup_tmp);
    result
}

fn write_durable(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| format!("create {}: {e}", path.display()))?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|e| format!("write {}: {e}", path.display()))
}

fn replace_file(from: &Path, to: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::Storage::FileSystem::{
            MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        };
        unsafe {
            MoveFileExW(
                &HSTRING::from(from.as_os_str()),
                &HSTRING::from(to.as_os_str()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        }
        .map_err(|e| format!("replace {}: {e}", to.display()))
    }
    #[cfg(not(windows))]
    fs::rename(from, to).map_err(|e| format!("replace {}: {e}", to.display()))
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let text = fs::read_to_string(path).ok()?;
    match serde_json::from_str(&text) {
        Ok(v) => Some(v),
        Err(e) => {
            tracing::warn!(file = %path.display(), error = %e, "invalid config json");
            None
        }
    }
}

fn bak_path(path: &Path) -> std::path::PathBuf {
    path.with_extension("json.bak")
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(std::path::PathBuf);
    impl Fixture {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("saura-save-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn path(&self) -> std::path::PathBuf {
            self.0.join("state.json")
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn successful_replacement_keeps_verified_previous_backup() {
        let fixture = Fixture::new();
        let path = fixture.path();
        atomic_save(&path, &vec![1]).unwrap();
        atomic_save(&path, &vec![2]).unwrap();
        assert_eq!(read_json::<Vec<i32>>(&path), Some(vec![2]));
        assert_eq!(read_json::<Vec<i32>>(&bak_path(&path)), Some(vec![1]));
    }

    #[test]
    fn failed_primary_commit_keeps_primary_and_backup() {
        let fixture = Fixture::new();
        let path = fixture.path();
        atomic_save(&path, &vec![1]).unwrap();
        let result = save_with_commit(&path, &vec![2], |from, to| {
            if to == path {
                Err("injected commit failure".into())
            } else {
                replace_file(from, to)
            }
        });
        assert!(result.is_err());
        assert_eq!(read_json::<Vec<i32>>(&path), Some(vec![1]));
        assert_eq!(read_json::<Vec<i32>>(&bak_path(&path)), Some(vec![1]));
        assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 2);
    }

    #[test]
    fn failed_backup_commit_does_not_replace_primary() {
        let fixture = Fixture::new();
        let path = fixture.path();
        atomic_save(&path, &vec![1]).unwrap();
        let result = save_with_commit(
            &path,
            &vec![2],
            |_, _| Err("injected backup failure".into()),
        );
        assert!(result.is_err());
        assert_eq!(read_json::<Vec<i32>>(&path), Some(vec![1]));
    }

    #[test]
    fn corrupt_primary_does_not_destroy_good_backup() {
        let fixture = Fixture::new();
        let path = fixture.path();
        atomic_save(&path, &vec![1]).unwrap();
        atomic_save(&path, &vec![2]).unwrap();
        fs::write(&path, b"{broken").unwrap();
        atomic_save(&path, &vec![3]).unwrap();
        assert_eq!(read_json::<Vec<i32>>(&bak_path(&path)), Some(vec![1]));
    }
}
