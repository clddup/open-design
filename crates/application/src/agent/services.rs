use super::*;
use serde::{Deserialize, Serialize};
mod profiles;
mod vault;
pub(super) use profiles::Profiles;
pub use profiles::{IconifySettings, Preferences};

pub type ServiceId = Uuid;

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Service {
    pub id: ServiceId,
    pub name: String,
    pub provider: Provider,
    pub endpoint: String,
    #[serde(skip)]
    pub has_key: bool,
    pub enabled: bool,
    pub models: Arc<[Model]>,
}

pub struct Configuration {
    pub id: Option<ServiceId>,
    pub name: String,
    pub provider: Provider,
    pub endpoint: String,
    pub key: String,
    pub models: Vec<Model>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ModelKey {
    pub service: ServiceId,
    pub id: String,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tuning {
    pub window: Option<usize>,
    pub effort: Effort,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Choice {
    pub key: ModelKey,
    pub tuning: Tuning,
}

impl Activity {
    pub fn first_model(&self) -> Option<Choice> {
        let service = self.services.iter().find(|s| s.enabled)?;
        Some(Choice {
            key: ModelKey {
                service: service.id,
                id: service.models.first()?.id.clone(),
            },
            tuning: Tuning::default(),
        })
    }
}

#[derive(Clone)]
pub(super) struct Connection {
    pub info: Service,
    pub(super) gateway: Option<Gateway>,
    temporary: bool,
    credential: Option<String>,
}

impl Connection {
    pub(super) fn new(gateway: Gateway, name: String) -> Self {
        let (provider, endpoint, has_key) = gateway.settings();
        let info = Service {
            id: Uuid::new_v4(),
            name: if name.is_empty() {
                gateway.label()
            } else {
                name
            },
            provider,
            endpoint,
            has_key,
            enabled: true,
            models: gateway.models.clone(),
        };
        Self {
            info,
            gateway: Some(gateway),
            temporary: true,
            credential: None,
        }
    }

    fn resolve(&self, choice: &Choice) -> Result<Gateway> {
        ensure!(self.info.enabled, "模型服务已停用");
        let model_window = self
            .info
            .models
            .iter()
            .find(|m| m.id == choice.key.id)
            .map(|model| model.window)
            .context("模型已移除，请重新选择")?;
        let gateway = self.gateway.as_ref().context("请重新设置 API Key")?;
        let mut options = gateway.options();
        options.window = choice
            .tuning
            .window
            .or(model_window)
            .unwrap_or(options.window);
        ensure!(
            model_window.is_none_or(|limit| options.window <= limit),
            "超过模型上下文窗口"
        );
        options.effort = choice.tuning.effort;
        gateway.clone().with_options(options)
    }
}

impl Jobs {
    pub(crate) fn iconify_settings(&self) -> IconifySettings {
        self.profiles.preferences.iconify.clone()
    }

    pub(crate) fn configure_iconify(&mut self, mut settings: IconifySettings) -> Result<()> {
        settings.endpoint = crate::iconify::validate_endpoint(&settings.endpoint)?;
        let mut preferences = (*self.profiles.preferences).clone();
        preferences.iconify = settings;
        self.profiles
            .save(&self.services, preferences)
            .context("Iconify 配置未保存")
    }

    fn index(&self, id: ServiceId) -> Result<usize> {
        self.services
            .iter()
            .position(|s| s.info.id == id)
            .context("服务已变更，请重新选择")
    }

    pub(super) fn resolve(&self, choice: &Choice) -> Result<Gateway> {
        self.services[self.index(choice.key.service)?].resolve(choice)
    }

    fn connect(
        &self,
        id: Option<ServiceId>,
        provider: Provider,
        endpoint: &str,
        key: String,
    ) -> Result<Gateway> {
        let previous = id
            .map(|id| self.index(id))
            .transpose()?
            .and_then(|i| self.services[i].gateway.as_ref());
        Gateway::connect(provider.name(), endpoint, key, previous)
    }

    pub(crate) fn configure(&mut self, config: Configuration) -> Result<()> {
        let name = config.name.trim();
        let index = config.id.map(|id| self.index(id)).transpose()?;
        ensure!(index.is_some() || self.services.len() < 64, "模型服务过多");
        let gateway = self
            .connect(
                config.id,
                config.provider,
                &config.endpoint,
                config.key.clone(),
            )?
            .enable(config.models)?;
        let mut connection = Connection::new(gateway, name.into());
        validate_name(&connection.info.name)?;
        let previous = index.map(|i| &self.services[i]);
        if let Some(old) = previous {
            if old.info.endpoint == connection.info.endpoint
                && old.info.provider == connection.info.provider
            {
                connection.info.id = old.info.id;
            }
            connection.info.enabled = old.info.enabled;
        }
        self.profiles.bind(&mut connection, previous, config.key)?;
        let mut next = self.services.clone();
        if let Some(i) = index {
            next[i] = connection;
        } else {
            next.push(connection);
        }
        self.commit_services(next)
    }

    pub(crate) fn enable(&mut self, id: ServiceId, enabled: bool) -> Result<()> {
        let i = self.index(id)?;
        ensure!(
            !enabled || self.services[i].gateway.is_some(),
            "请重新设置 API Key"
        );
        let mut next = self.services.clone();
        next[i].info.enabled = enabled;
        self.commit_services(next)
    }

    pub(crate) fn remove(&mut self, id: ServiceId) -> Result<()> {
        let i = self.index(id)?;
        let mut next = self.services.clone();
        next.remove(i);
        self.commit_services(next)
    }

    pub(crate) fn discover(
        &mut self,
        id: Option<ServiceId>,
        provider: Provider,
        endpoint: String,
        key: String,
        reply: mpsc::Sender<Result<Vec<Model>>>,
    ) {
        if let Some(previous) = self.discovery.take() {
            previous.abort();
        }
        let service = self.connect(id, provider, &endpoint, key);
        self.discovery = Some(self.runtime.spawn(async move {
            let result = async {
                tokio::time::timeout(std::time::Duration::from_secs(12), service?.discover())
                    .await
                    .context("获取模型超时")?
            }
            .await;
            // Closing or changing the form drops the receiver for this exact query.
            let _ = reply.send(result);
        }));
    }
}

fn validate_name(name: &str) -> Result<()> {
    ensure!(
        name.len() <= 160 && !name.chars().any(char::is_control),
        "服务名称无效"
    );
    Ok(())
}
