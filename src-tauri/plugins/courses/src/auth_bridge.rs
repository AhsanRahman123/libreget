use std::sync::{Arc, OnceLock};

use async_trait::async_trait;

#[async_trait]
pub trait AuthWebviewProvider: Send + Sync {
    async fn authenticate_hotmart(
        &self,
        email: &str,
        password: &str,
    ) -> anyhow::Result<Vec<(String, String)>>;

    async fn authenticate_udemy(&self, email: &str) -> anyhow::Result<Vec<(String, String)>>;

    async fn udemy_api_get(&self, portal_name: &str, url: &str) -> anyhow::Result<String>;
}

static AUTH_PROVIDER: OnceLock<Arc<dyn AuthWebviewProvider>> = OnceLock::new();

pub fn set_auth_webview_provider(
    provider: Arc<dyn AuthWebviewProvider>,
) -> Result<(), Arc<dyn AuthWebviewProvider>> {
    AUTH_PROVIDER.set(provider)
}

pub fn auth_webview_provider() -> Option<&'static dyn AuthWebviewProvider> {
    AUTH_PROVIDER.get().map(|p| p.as_ref())
}
