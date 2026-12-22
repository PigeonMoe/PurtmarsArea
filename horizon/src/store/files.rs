//! Horizon binds data_files() to the mod making the call. The guest never
//! receives a host path. Keep only its static proxy, never a borrowed host.
use mod_api::{ConfigFileError, ConfigFiles, ConfigPath, ServerHost};
use std::cell::Cell;

// The Wasm guest has one thread and the file capability is a static proxy.
// Host calls still validate the current owner and phase on every operation.
thread_local! {
    static FILES: Cell<Option<&'static dyn ConfigFiles>> = const { Cell::new(None) };
}

#[derive(Clone)]
pub enum Store {
    Server,
    #[cfg(test)]
    Directory(std::path::PathBuf),
}

fn files() -> Result<&'static dyn ConfigFiles, String> {
    FILES.get().ok_or_else(|| "领地文件服务未初始化".into())
}

fn path(name: &str) -> Result<ConfigPath, String> {
    ConfigPath::new(name).map_err(|e| format!("{name}: {e}"))
}

impl Store {
    pub fn server(host: &dyn ServerHost) -> Self {
        FILES.set(Some(host.data_files()));
        Self::Server
    }

    #[cfg(test)]
    pub fn new(directory: std::path::PathBuf) -> Self {
        Self::Directory(directory)
    }

    pub(super) fn read(&self, name: &str) -> Result<Option<String>, String> {
        let file = path(name)?;
        #[cfg(test)]
        if let Self::Directory(dir) = self {
            return match std::fs::read_to_string(dir.join(name)) {
                Ok(contents) => Ok(Some(contents)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(format!("{name}: {e}")),
            };
        }
        match files()?.read(&file) {
            Ok(bytes) => String::from_utf8(bytes)
                .map(Some)
                .map_err(|e| format!("{name}: {e}")),
            Err(ConfigFileError::NotFound) => Ok(None),
            Err(e) => Err(format!("{name}: {e}")),
        }
    }

    pub(super) fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let file = path(name)?;
        #[cfg(test)]
        if let Self::Directory(dir) = self {
            use std::io::Write;
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            let mut staging = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
            staging.write_all(bytes).map_err(|e| e.to_string())?;
            staging.persist(dir.join(name)).map_err(|e| e.to_string())?;
            return Ok(());
        }
        // ConfigFiles::write atomically replaces the file or leaves it unchanged.
        files()?
            .write(&file, bytes)
            .map_err(|e| format!("{name}: {e}"))
    }

    pub(super) fn legacy_names(&self) -> Result<Vec<String>, String> {
        let mut names = Vec::new();
        #[cfg(test)]
        if let Self::Directory(dir) = self {
            for entry in std::fs::read_dir(dir.join("legacy-save")).map_err(|e| e.to_string())? {
                let name = entry.map_err(|e| e.to_string())?.file_name();
                names.push(name.into_string().map_err(|_| "无效旧世界名称")?);
            }
            names.sort();
            return Ok(names);
        }
        let folder = path("legacy-save")?;
        loop {
            let page = files()?
                .list(
                    &folder,
                    names.last().map(String::as_str),
                    mod_api::CONFIG_LIST_MAX as u32,
                )
                .map_err(|e| format!("legacy-save: {e}"))?;
            if page.is_empty() {
                return Ok(names);
            }
            names.extend(page.into_iter().map(|entry| entry.name));
        }
    }
}
