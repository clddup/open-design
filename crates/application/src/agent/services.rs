use super::*;

pub type ServiceId = Uuid;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Service {
    pub id: ServiceId,
    pub name: String,
    pub provider: Provider,
    pub endpoint: String,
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

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ModelKey {
    pub service: ServiceId,
    pub id: String,
}

#[derive(Clone, Copy, Default)]
pub struct Tuning {
    pub window: Option<usize>,
    pub effort: Effort,
}

#[derive(Clone)]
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

pub(super) struct Connection {
    pub info: Service,
    gateway: Gateway,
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
        Self { info, gateway }
    }

    fn resolve(&self, choice: &Choice) -> Result<Gateway> {
        ensure!(self.info.enabled, "模型服务已停用");
        let model = self
            .info
            .models
            .iter()
            .find(|m| m.id == choice.key.id)
            .context("模型已移除，请重新选择")?;
        let mut options = self.gateway.options();
        options.window = choice
            .tuning
            .window
            .or(model.window)
            .unwrap_or(options.window);
        ensure!(
            model.window.is_none_or(|limit| options.window <= limit),
            "超过模型上下文窗口"
        );
        options.max_output = options.max_output.min((options.window / 4).max(1024));
        options.effort = choice.tuning.effort;
        self.gateway.clone().with_options(options)
    }
}

impl Jobs {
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
            .map(|i| &self.services[i].gateway);
        Gateway::connect(provider.name(), endpoint, key, previous)
    }

    pub(crate) fn configure(&mut self, config: Configuration) -> Result<()> {
        let name = config.name.trim();
        ensure!(
            name.len() <= 160 && !name.chars().any(char::is_control),
            "服务名称无效"
        );
        let gateway = self
            .connect(config.id, config.provider, &config.endpoint, config.key)?
            .enable(config.models)?;
        let mut connection = Connection::new(gateway, name.into());
        if let Some(id) = config.id {
            let index = self.index(id)?;
            let old = &self.services[index].info;
            if old.endpoint == connection.info.endpoint && old.provider == connection.info.provider
            {
                connection.info.id = id;
            }
            connection.info.enabled = old.enabled;
            self.services[index] = connection;
        } else {
            ensure!(self.services.len() < 64, "模型服务过多");
            self.services.push(connection);
        }
        Ok(())
    }

    pub(crate) fn enable(&mut self, id: ServiceId, enabled: bool) -> Result<()> {
        let i = self.index(id)?;
        self.services[i].info.enabled = enabled;
        Ok(())
    }

    pub(crate) fn remove(&mut self, id: ServiceId) -> Result<()> {
        let i = self.index(id)?;
        self.services.remove(i);
        Ok(())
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
