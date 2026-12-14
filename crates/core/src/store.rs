use crate::{Result, crypto, model::*};
use anyhow::{Context, ensure};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

impl Provider {
    // Fetching the model list and saving a provider must use the same credentials.
    pub fn apply_credentials(&mut self, old: Option<&Self>, key: Option<&str>) -> Result<()> {
        let saved = old.filter(|p| p.base_url.trim_end_matches('/') == self.base_url.trim_end_matches('/'));
        let changed = old.is_some() && saved.is_none();
        self.protected_key = match key.map(str::trim).filter(|s| !s.is_empty()) {
            Some(key) => Some(crypto::protect(key)?),
            None => {
                ensure!(!changed || !matches!(self.mode, AuthMode::Api | AuthMode::Mixed),
                    "API 地址已更改，请重新填写 API Key");
                saved.and_then(|p| p.protected_key.clone())
            }
        };
        for (name, value) in &mut self.headers {
            if value.is_empty() {
                ensure!(!changed, "API 地址已更改，请重新填写或移除空白自定义请求头");
                if let Some(v) = saved.and_then(|p| p.headers.get(name)) {
                    *value = v.clone();
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct Store {
    pub root: PathBuf,
}
pub(crate) fn private_dir(path: &Path) -> Result<()> {
    crate::sessions::no_links(path)?;
    let mut options = fs::DirBuilder::new();
    options.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        options.mode(0o700);
    }
    options.create(path)?;
    Ok(())
}
pub(crate) fn private_file(path: &Path, create_new: bool) -> Result<fs::File> {
    crate::sessions::no_links(path)?;
    let mut options = fs::OpenOptions::new();
    options.write(true);
    if create_new {
        options.create_new(true);
    } else {
        options.create(true).truncate(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    Ok(file)
}
pub(crate) fn sync_parent(path: &Path) -> Result<()> {
    #[cfg(unix)]
    fs::File::open(path.parent().context("文件没有父目录")?)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("文件没有父目录")?;
    private_dir(parent)?;
    crate::sessions::no_links(path)?;
    let temp = parent.join(format!(".{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut f = private_file(&temp, true)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            #[link(name = "kernel32")]
            unsafe extern "system" {
                fn MoveFileExW(a: *const u16, b: *const u16, flags: u32) -> i32;
            }
            let a: Vec<u16> = temp.as_os_str().encode_wide().chain([0]).collect();
            let b: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
            ensure!(
                unsafe { MoveFileExW(a.as_ptr(), b.as_ptr(), 1 | 8) } != 0,
                "原子替换失败：{}",
                std::io::Error::last_os_error()
            );
        }
        #[cfg(not(windows))]
        fs::rename(&temp, path)?;
        sync_parent(path)?;
        Ok(())
    })();
    let _ = fs::remove_file(temp);
    result
}
impl Store {
    pub fn open(root: PathBuf) -> Result<Self> {
        private_dir(&root)?;
        Ok(Self { root })
    }
    pub fn default_root() -> PathBuf {
        PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("EasySwitch")
    }
    pub fn legacy_root(&self) -> Result<Option<PathBuf>> {
        Ok(self.read("legacy-store.json", None)?.or_else(|| {
            (self.root == Self::default_root()).then(|| self.root.with_file_name("CodexSwitch"))
        }))
    }
    pub fn cleanup_operations(&self) -> Result<()> {
        let settings = self.settings()?;
        let mut roots = vec![self.root.clone()];
        if let Some(legacy) = self.legacy_root()? {
            if legacy != self.root {
                roots.push(legacy);
            }
        }
        let mut allowed = roots.clone();
        allowed.push(settings.codex_home);
        allowed.extend(settings.sqlite_home);
        let errors: Vec<_> = roots
            .iter()
            .filter_map(|root| {
                crate::journal::cleanup(root, &allowed)
                    .err()
                    .map(|e| format!("{}：{e}", root.display()))
            })
            .collect();
        ensure!(errors.is_empty(), "{}", errors.join("；"));
        Ok(())
    }
    pub fn read<T: DeserializeOwned>(&self, name: &str, fallback: T) -> Result<T> {
        let p = self.root.join(name);
        if !p.exists() {
            return Ok(fallback);
        }
        Ok(serde_json::from_slice(&fs::read(p)?)?)
    }
    pub fn save<T: Serialize>(&self, name: &str, value: &T) -> Result<()> {
        atomic_write(&self.root.join(name), &serde_json::to_vec_pretty(value)?)
    }
    pub fn providers(&self) -> Result<Vec<Provider>> {
        let mut all: Vec<Provider> = self.read("providers.json", vec![Provider::official()])?;
        let legacy_fast = self.settings()?.native_fast_unlock;
        for p in &mut all {
            // Missing fields inherit the old switch; explicit per-provider choices always win.
            p.native_fast_unlock.get_or_insert(legacy_fast && matches!(p.mode, AuthMode::Api | AuthMode::Aggregate));
            if let Some(cipher) = &p.protected_headers {
                p.headers = serde_json::from_str(&crypto::unprotect(cipher)?)?;
            }
        }
        Ok(all)
    }
    fn save_providers(&self, all: &[Provider]) -> Result<()> {
        let mut encrypted = all.to_vec();
        for p in &mut encrypted {
            p.protected_headers = if p.headers.is_empty() {
                None
            } else {
                Some(crypto::protect(&serde_json::to_string(&p.headers)?)?)
            };
            p.headers.clear();
        }
        self.save("providers.json", &encrypted)
    }
    pub fn settings(&self) -> Result<Settings> {
        let mut s: Settings = self.read("settings.json", Settings::default())?;
        s.active_provider_id = self.read("active-provider.json", s.active_provider_id)?;
        Ok(s)
    }
    pub fn runtime_key(&self) -> Result<String> {
        let mut s = self.settings()?;
        if let Some(key) = s.runtime_key {
            return crypto::unprotect(&key);
        }
        let key = uuid::Uuid::new_v4().to_string() + &uuid::Uuid::new_v4().to_string();
        s.runtime_key = Some(crypto::protect(&key)?);
        self.save("settings.json", &s)?;
        Ok(key)
    }
    pub fn synchronize_active(&self) -> Result<()> {
        let s = self.settings()?;
        let path = s.codex_home.join("config.toml");
        let text = if path.exists() {
            fs::read_to_string(path)?
        } else {
            String::new()
        };
        let doc = text
            .parse::<toml_edit::DocumentMut>()
            .map_err(|_| anyhow::anyhow!("配置语法无效，无法同步当前供应商"))?;
        let id = doc
            .get("model_provider")
            .and_then(toml_edit::Item::as_str)
            .unwrap_or("openai");
        let active = self
            .providers()?
            .into_iter()
            .find(|p| p.provider_id() == id)
            .map(|p| p.id);
        self.save("active-provider.json", &active)
    }
    pub fn save_provider(&self, mut p: Provider, key: Option<String>) -> Result<()> {
        let mut all = self.providers()?;
        let old = all.iter().find(|x| x.id == p.id);
        p.native_fast_unlock = Some(p.native_fast_unlock.or_else(|| old.and_then(|p| p.native_fast_unlock)).unwrap_or(false));
        p.apply_credentials(old, key.as_deref())?;
        p.validate(&all)?;
        if let Some(i) = all.iter().position(|x| x.id == p.id) {
            all[i] = p;
        } else {
            all.push(p);
        }
        self.save_providers(&all)
    }
    pub fn delete_provider(&self, id: &str) -> Result<()> {
        let mut all = self.providers()?;
        ensure!(id != "official", "不能删除官方登录入口");
        ensure!(
            self.settings()?.active_provider_id.as_deref() != Some(id),
            "请先切换到其他供应商"
        );
        ensure!(
            !all.iter()
                .any(|p| p.members.iter().any(|m| m.provider_id == id)),
            "供应商仍被聚合路由引用"
        );
        all.retain(|p| p.id != id);
        self.save_providers(&all)
    }
    pub fn migrate(&self, legacy: &Path) -> Result<bool> {
        if self.root.join("migration.json").exists() || !legacy.join("providers.json").exists() {
            return Ok(false);
        }
        ensure!(
            !self.root.join("providers.json").exists(),
            "新版已有数据，不能覆盖导入旧版"
        );
        crate::sessions::no_links(legacy)?;
        ensure!(
            crate::journal::list(&legacy.join("operations"), true)?
                .iter()
                .all(|m| matches!(m.state.as_str(), "Complete" | "Restored" | "RolledBack")),
            "旧版存在未完成操作，请先在旧版恢复后重新导入"
        );
        let old = Self {
            root: legacy.to_owned(),
        };
        let all = old.providers()?;
        for p in &all {
            if let Some(k) = &p.protected_key {
                crypto::unprotect(k).context("旧版密钥无法由当前 Windows 用户解密")?;
            }
        }
        let settings = old.settings()?;
        // Legacy journal paths are intentionally kept anchored to the original store.
        // A read-only pointer avoids breaking absolute Stage/Backup references.
        let mut journal = crate::journal::Journal::new(&self.root, "首次导入旧版数据")?;
        journal.stage(
            &self.root.join("legacy-store.json"),
            Some(&serde_json::to_vec(&legacy)?),
        )?;
        for item in fs::read_dir(legacy)? {
            let item = item?;
            let name = item.file_name().to_string_lossy().to_string();
            if name.starts_with("official-auth-") && name.ends_with(".json") {
                crate::sessions::no_links(&item.path())?;
                journal.stage_file(&self.root.join(name), &item.path())?;
            }
        }
        journal.stage(
            &self.root.join("settings.json"),
            Some(&serde_json::to_vec_pretty(&settings)?),
        )?;
        journal.stage(
            &self.root.join("providers.json"),
            Some(&serde_json::to_vec_pretty(&all)?),
        )?;
        journal.stage(
            &self.root.join("migration.json"),
            Some(&serde_json::to_vec(
                &serde_json::json!({"version":1,"source":legacy,"completedAt":chrono::Utc::now()}),
            )?),
        )?;
        journal.commit()?;
        Ok(true)
    }
}
