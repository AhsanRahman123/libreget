use libreget_plugin_sdk::{LibregetPlugin, PluginHost};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub struct ConvertPlugin {
    host: Option<Arc<dyn PluginHost>>,
    active_conversions: Arc<tokio::sync::Mutex<HashMap<u64, CancellationToken>>>,
}

impl ConvertPlugin {
    pub fn new() -> Self {
        Self {
            host: None,
            active_conversions: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
        }
    }
}

pub fn manifest() -> libreget_plugin_sdk::PluginManifest {
    serde_json::from_str(include_str!("../plugin.json")).expect("valid convert manifest")
}

impl LibregetPlugin for ConvertPlugin {
    fn id(&self) -> &str {
        "convert"
    }
    fn name(&self) -> &str {
        "Media Converter"
    }
    fn version(&self) -> &str {
        env!("CARGO_PKG_VERSION")
    }

    fn initialize(&mut self, host: Arc<dyn PluginHost>) -> anyhow::Result<()> {
        self.host = Some(host);
        Ok(())
    }

    fn handle_command(
        &self,
        command: String,
        args: serde_json::Value,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<serde_json::Value, String>> + Send + 'static>,
    > {
        let host = self.host.clone();
        let active = self.active_conversions.clone();
        Box::pin(async move {
            match command.as_str() {
                "probe_file" => {
                    let path: String =
                        serde_json::from_value(args.get("path").cloned().ok_or("missing 'path'")?)
                            .map_err(|e| e.to_string())?;
                    let info = libreget_core::core::ffmpeg::probe(std::path::Path::new(&path))
                        .await
                        .map_err(|e| e.to_string())?;
                    serde_json::to_value(info).map_err(|e| e.to_string())
                }

                "convert_file" => {
                    let mut options: libreget_core::core::ffmpeg::ConversionOptions =
                        serde_json::from_value(
                            args.get("options").cloned().ok_or("missing 'options'")?,
                        )
                        .map_err(|e| e.to_string())?;
                    let explicit_dest: Option<String> = args
                        .get("destinationUri")
                        .or_else(|| args.get("destination_uri"))
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_string())
                        .filter(|s| libreget_core::fs_paths::is_virtual_output_uri(s));

                    let conversion_id = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis() as u64;

                    let mut virtual_export: Option<(String, String, std::path::PathBuf)> = None;
                    if libreget_core::fs_paths::is_virtual_output_uri(&options.output_path) {
                        let trimmed = options.output_path.trim().to_string();
                        let (base_uri, file_name) = match trimmed.rsplit_once('/') {
                            Some((dir, name)) if !name.is_empty() => {
                                (dir.to_string(), name.to_string())
                            }
                            _ => (trimmed.clone(), "converted.mp4".to_string()),
                        };
                        let stage_dir =
                            libreget_core::fs_paths::resolve_local_output_dir(&base_uri)
                                .join(format!("convert_stage_{}", conversion_id));
                        let _ = std::fs::create_dir_all(&stage_dir);
                        let local_out = stage_dir.join(&file_name);
                        options.output_path = local_out.to_string_lossy().into_owned();
                        virtual_export = Some((base_uri, file_name, stage_dir));
                    } else if let Some(dest_uri) = explicit_dest {
                        let file_name = std::path::Path::new(&options.output_path)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .filter(|s| !s.is_empty())
                            .unwrap_or("converted.mp4")
                            .to_string();
                        let stage_dir =
                            libreget_core::fs_paths::resolve_local_output_dir(&dest_uri)
                                .join(format!("convert_stage_{}", conversion_id));
                        let _ = std::fs::create_dir_all(&stage_dir);
                        let local_out = stage_dir.join(&file_name);
                        options.output_path = local_out.to_string_lossy().into_owned();
                        virtual_export = Some((dest_uri, file_name, stage_dir));
                    }

                    let cancel_token = CancellationToken::new();
                    active
                        .lock()
                        .await
                        .insert(conversion_id, cancel_token.clone());

                    let host = host.clone().ok_or("Plugin not initialized")?;
                    let active = active.clone();

                    tokio::spawn(async move {
                        let (tx, mut rx) =
                            mpsc::channel::<libreget_core::models::progress::ProgressUpdate>(32);

                        let host_progress = host.clone();
                        let cid = conversion_id;
                        let progress_forwarder = tokio::spawn(async move {
                            while let Some(update) = rx.recv().await {
                                let _ = host_progress.emit_event(
                                    "convert-progress",
                                    serde_json::json!({ "id": cid, "percent": update.percent }),
                                );
                            }
                        });

                        let result =
                            libreget_core::core::ffmpeg::convert(&options, cancel_token, tx).await;
                        let _ = progress_forwarder.await;
                        active.lock().await.remove(&conversion_id);

                        match result {
                            Ok(mut conv_result) => {
                                if conv_result.success {
                                    if let Some((dest_uri, file_name, stage_dir)) = virtual_export {
                                        let title_stem = std::path::Path::new(&file_name)
                                            .file_stem()
                                            .and_then(|s| s.to_str())
                                            .unwrap_or(&file_name);
                                        if let Some(exported) = host
                                            .export_output(
                                                std::path::Path::new(&conv_result.output_path),
                                                title_stem,
                                                "convert",
                                                &dest_uri,
                                                false,
                                            )
                                            .await
                                        {
                                            conv_result.output_path =
                                                exported.to_string_lossy().into_owned();
                                        }
                                        let _ = std::fs::remove_dir_all(&stage_dir);
                                    }
                                } else if let Some((_, _, stage_dir)) = virtual_export {
                                    let _ = std::fs::remove_dir_all(&stage_dir);
                                }
                                let _ = host.emit_event(
                                    "convert-complete",
                                    serde_json::json!({
                                        "id": conversion_id,
                                        "success": conv_result.success,
                                        "result": conv_result,
                                        "error": conv_result.error,
                                    }),
                                );
                            }
                            Err(e) => {
                                if let Some((_, _, stage_dir)) = virtual_export {
                                    let _ = std::fs::remove_dir_all(&stage_dir);
                                }
                                let _ = host.emit_event(
                                    "convert-complete",
                                    serde_json::json!({
                                        "id": conversion_id,
                                        "success": false,
                                        "result": null,
                                        "error": e.to_string(),
                                    }),
                                );
                            }
                        }
                    });

                    serde_json::to_value(conversion_id).map_err(|e| e.to_string())
                }

                "cancel_conversion" => {
                    let conversion_id: u64 = serde_json::from_value(
                        args.get("conversionId")
                            .or(args.get("conversion_id"))
                            .cloned()
                            .ok_or("missing 'conversionId'")?,
                    )
                    .map_err(|e| e.to_string())?;

                    let mut map = active.lock().await;
                    match map.remove(&conversion_id) {
                        Some(token) => {
                            token.cancel();
                            Ok(serde_json::json!("Conversion cancelled"))
                        }
                        None => Err("No active conversion for this ID".to_string()),
                    }
                }

                "get_hwaccel_info" => {
                    let info = libreget_core::core::hwaccel::detect_hwaccel().await;
                    serde_json::to_value(info).map_err(|e| e.to_string())
                }

                _ => Err(format!("Unknown command: {}", command)),
            }
        })
    }

    fn commands(&self) -> Vec<String> {
        vec![
            "probe_file".into(),
            "convert_file".into(),
            "cancel_conversion".into(),
            "get_hwaccel_info".into(),
        ]
    }
}
