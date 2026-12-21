use super::*;
use std::{collections::HashSet, io::Write};

const FILE: &str = "model-services.json";
const LIMIT: u64 = 64 * 1024 * 1024;

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Preferences {
    pub active: Option<ModelKey>,
    pub tuning: Vec<Choice>,
    #[serde(default)]
    pub iconify: IconifySettings,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct IconifySettings {
    pub enabled: bool,
    pub endpoint: String,
}

impl Default for IconifySettings {
    fn default() -> Self {
        Self {
            enabled: false,
            endpoint: crate::iconify::default_endpoint(),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Saved {
    info: Service,
    credential: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct File {
    version: u32,
    services: Vec<Saved>,
    preferences: Preferences,
}

pub(in crate::agent) struct Profiles {
    root: PathBuf,
    writable: bool,
    digest: Option<String>,
    pub(in crate::agent) preferences: Arc<Preferences>,
}

impl Saved {
    fn restore(self, key: Option<String>, locator: String) -> Result<Connection> {
        let Self {
            mut info,
            credential: old_credential,
        } = self;
        validate_name(&info.name)?;
        let key = old_credential
            .as_ref()
            .map(|_| key.context("无法读取 API Key"))
            .transpose();
        let gateway = match key {
            Ok(value) => Some(
                Gateway::connect(
                    info.provider.name(),
                    &info.endpoint,
                    value.unwrap_or_default(),
                    None,
                )?
                .enable(info.models.to_vec())?,
            ),
            // Keep the service editable if system credential access is denied.
            Err(_) => None,
        };
        let credential = if gateway.is_some() {
            Some(locator)
        } else {
            old_credential
        };
        info.has_key = gateway.is_some() && credential.is_some();
        Ok(Connection {
            info,
            gateway,
            credential,
            temporary: false,
        })
    }
}

impl Profiles {
    pub(in crate::agent) fn open(
        root: &Path,
        services: &mut Vec<Connection>,
        error: &mut Option<String>,
    ) -> Result<Self> {
        let mut profiles = Self {
            root: root.canonicalize()?,
            writable: true,
            digest: None,
            preferences: Arc::default(),
        };
        match profiles.read() {
            Ok(Some((saved, preferences))) => {
                profiles.preferences = Arc::new(preferences);
                services.extend(saved);
            }
            Ok(None) => {}
            Err(_) => {
                profiles.writable = false;
                *error = Some("无法读取 model-services.json，已保留原文件，暂不覆盖".into());
            }
        }
        Ok(profiles)
    }

    fn read(&mut self) -> Result<Option<(Vec<Connection>, Preferences)>> {
        let path = self.root.join(FILE);
        if !path.try_exists()? {
            return Ok(None);
        }
        let data = crate::assets::local(&path, LIMIT)?;
        self.digest = Some(storage::digest(&data));
        let file: File = serde_json::from_slice(&data)?;
        ensure!(
            file.version == 1 && file.services.len() <= 64,
            "无法加载服务"
        );
        let mut ids = HashSet::new();
        let mut services = Vec::new();
        let credentials = vault::load_all().ok().flatten().unwrap_or_default();
        for saved in file.services {
            let id = saved.info.id;
            ensure!(ids.insert(id), "服务重复");
            let locator = vault::locator(&self.root, &saved.info);
            services.push(saved.restore(credentials.get(&locator).cloned(), locator)?);
        }
        let prefs = file.preferences.filtered(&services);
        Ok(Some((services, prefs)))
    }

    pub(super) fn bind(
        &self,
        new: &mut Connection,
        previous: Option<&Connection>,
        mut key: String,
    ) -> Result<()> {
        ensure!(self.writable, "请先恢复模型配置文件");
        new.temporary = false;
        if !new.info.has_key {
            return Ok(());
        }
        if key.is_empty() {
            let old = previous.context("请重新填写 API Key")?;
            ensure!(
                !old.temporary,
                "请填写 API Key，环境变量中的密钥不会自动保存"
            );
            let token = old.credential.as_ref().context("缺少已保存的凭据")?;
            if old.info.id == new.info.id {
                new.credential = Some(token.clone());
                return Ok(());
            }
            // Only reached when Gateway::connect allowed reuse across compatible API formats.
            key = vault::load(&self.root, &old.info, token)?;
        }
        new.credential = Some(vault::save(&self.root, &new.info, &key)?);
        Ok(())
    }

    pub(super) fn save(
        &mut self,
        connections: &[Connection],
        preferences: Preferences,
    ) -> Result<()> {
        ensure!(self.writable, "请先恢复模型配置文件");
        let services = connections
            .iter()
            .filter(|s| !s.temporary)
            .map(|s| Saved {
                info: s.info.clone(),
                credential: s.credential.clone(),
            })
            .collect();
        let file = File {
            version: 1,
            services,
            preferences,
        };
        let bytes = serde_json::to_vec(&file)?;
        ensure!(bytes.len() as u64 <= LIMIT, "模型配置过大");
        self.replace(&bytes)?;
        self.preferences = Arc::new(file.preferences);
        Ok(())
    }

    fn replace(&mut self, bytes: &[u8]) -> Result<()> {
        // A second app instance may still be open while an upgrade is being tried.
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(self.root.join("model-services.lock"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => {
                anyhow::bail!("另一实例正在保存模型配置")
            }
            Err(std::fs::TryLockError::Error(err)) => return Err(err).context("无法锁定模型配置"),
        }
        let path = self.root.join(FILE);
        let current = if path.try_exists()? {
            Some(storage::digest(&crate::assets::local(&path, LIMIT)?))
        } else {
            None
        };
        ensure!(current == self.digest, "配置已在其他实例更改，请重启后再试");
        let mut temp = tempfile::NamedTempFile::new_in(&self.root)?;
        temp.write_all(bytes)?;
        temp.as_file().sync_all()?;
        temp.persist(path).map_err(|e| e.error)?;
        self.digest = Some(storage::digest(bytes));
        Ok(())
    }

    fn retire(&self, old: &[Connection], keep: &[Connection]) -> Result<()> {
        for item in old {
            if let Some(token) = &item.credential
                && !keep
                    .iter()
                    .any(|k| k.info.id == item.info.id && k.credential == item.credential)
            {
                vault::remove(&self.root, &item.info, token)?;
            }
        }
        Ok(())
    }
}

impl Preferences {
    fn filtered(mut self, services: &[Connection]) -> Self {
        let model = |key: &ModelKey| {
            services
                .iter()
                .find(|s| !s.temporary && s.info.id == key.service)
                .and_then(|s| s.info.models.iter().find(|m| m.id == key.id))
        };
        self.active = self.active.filter(|key| model(key).is_some());
        self.tuning.retain(|c| {
            model(&c.key).is_some_and(|m| {
                c.tuning
                    .window
                    .is_none_or(|n| (1024..=m.window.unwrap_or(16_777_216)).contains(&n))
            })
        });
        self
    }
}

impl Jobs {
    pub(super) fn commit_services(&mut self, next: Vec<Connection>) -> Result<()> {
        let preferences = (*self.profiles.preferences).clone().filtered(&next);
        if let Err(err) = self.profiles.save(&next, preferences) {
            self.profiles.retire(&next, &self.services)?;
            return Err(err.context("模型配置未保存"));
        }
        let old = std::mem::replace(&mut self.services, next);
        if let Err(e) = self.profiles.retire(&old, &self.services) {
            self.config_error = Some(e.to_string());
        }
        Ok(())
    }

    pub(crate) fn prefer(&mut self, choice: Choice, select: bool) -> Result<()> {
        let service = &self.services[self.index(choice.key.service)?];
        if service.temporary {
            return Ok(());
        }
        service.resolve(&choice)?;
        let mut prefs = (*self.profiles.preferences).clone();
        if select {
            prefs.active = Some(choice.key.clone());
        }
        prefs.tuning.retain(|c| c.key != choice.key);
        if choice.tuning != Tuning::default() {
            prefs.tuning.push(choice);
        }
        self.profiles
            .save(&self.services, prefs)
            .context("模型偏好未保存")
    }
}
