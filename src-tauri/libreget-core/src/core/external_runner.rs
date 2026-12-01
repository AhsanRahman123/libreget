use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone)]
pub struct RunnerOutput {
    pub success: bool,
    pub exit_code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

pub type LineCallback = Box<dyn FnMut(&str) + Send>;

#[async_trait]
pub trait ExternalRunner: Send + Sync {
    async fn is_available(&self, tool: &str) -> bool;

    fn is_available_sync(&self, _tool: &str) -> bool {
        false
    }

    async fn version(&self, _tool: &str) -> Option<String> {
        None
    }

    async fn update_tool(
        &self,
        _tool: &str,
        _channel: Option<&str>,
    ) -> anyhow::Result<Option<String>> {
        Ok(None)
    }

    async fn run(
        &self,
        tool: &str,
        args: &[String],
        cancel: Option<CancellationToken>,
    ) -> anyhow::Result<RunnerOutput>;

    async fn run_streaming(
        &self,
        tool: &str,
        args: &[String],
        cancel: CancellationToken,
        mut on_stdout: LineCallback,
        mut on_stderr: LineCallback,
    ) -> anyhow::Result<RunnerOutput> {
        let output = self.run(tool, args, Some(cancel)).await?;
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            on_stdout(line);
        }
        for line in String::from_utf8_lossy(&output.stderr).lines() {
            on_stderr(line);
        }
        Ok(output)
    }
}

static EXTERNAL_RUNNER: OnceLock<Arc<dyn ExternalRunner>> = OnceLock::new();

pub fn set_external_runner(runner: Arc<dyn ExternalRunner>) -> Result<(), Arc<dyn ExternalRunner>> {
    EXTERNAL_RUNNER.set(runner)
}

pub fn external_runner() -> Option<&'static dyn ExternalRunner> {
    EXTERNAL_RUNNER.get().map(|r| r.as_ref())
}
