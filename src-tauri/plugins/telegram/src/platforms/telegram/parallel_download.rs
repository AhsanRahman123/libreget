use std::path::Path;
use std::sync::{Arc, OnceLock};

use grammers_client::grammers_tl_types as tl;
use grammers_client::Client;
use tokio::io::AsyncWriteExt;
use tokio::sync::{mpsc, Mutex};
use tokio_util::sync::CancellationToken;

pub struct MediaLocation {
    pub location: tl::enums::InputFileLocation,
    pub size: u64,
    pub dc_id: i32,
    pub mime_type: String,
}

pub fn media_to_location(media: &tl::enums::MessageMedia) -> Option<MediaLocation> {
    match media {
        tl::enums::MessageMedia::Document(doc_media) => {
            let doc = match doc_media.document.as_ref()? {
                tl::enums::Document::Document(d) => d,
                tl::enums::Document::Empty(_) => return None,
            };
            let location = tl::enums::InputFileLocation::InputDocumentFileLocation(
                tl::types::InputDocumentFileLocation {
                    id: doc.id,
                    access_hash: doc.access_hash,
                    file_reference: doc.file_reference.clone(),
                    thumb_size: String::new(),
                },
            );
            Some(MediaLocation {
                location,
                size: doc.size as u64,
                dc_id: doc.dc_id,
                mime_type: doc.mime_type.clone(),
            })
        }
        tl::enums::MessageMedia::Photo(photo_media) => {
            let photo = match photo_media.photo.as_ref()? {
                tl::enums::Photo::Photo(p) => p,
                tl::enums::Photo::Empty(_) => return None,
            };
            let largest = photo
                .sizes
                .iter()
                .filter_map(|s| match s {
                    tl::enums::PhotoSize::Size(ps) => Some(ps),
                    _ => None,
                })
                .max_by_key(|ps| ps.size)?;

            let location = tl::enums::InputFileLocation::InputPhotoFileLocation(
                tl::types::InputPhotoFileLocation {
                    id: photo.id,
                    access_hash: photo.access_hash,
                    file_reference: photo.file_reference.clone(),
                    thumb_size: largest.r#type.clone(),
                },
            );
            Some(MediaLocation {
                location,
                size: largest.size as u64,
                dc_id: photo.dc_id,
                mime_type: "image/jpeg".to_string(),
            })
        }
        _ => None,
    }
}

fn extract_messages(result: tl::enums::messages::Messages) -> Vec<tl::enums::Message> {
    match result {
        tl::enums::messages::Messages::Messages(m) => m.messages,
        tl::enums::messages::Messages::Slice(m) => m.messages,
        tl::enums::messages::Messages::ChannelMessages(m) => m.messages,
        tl::enums::messages::Messages::NotModified(_) => vec![],
    }
}

pub async fn fetch_raw_media(
    client: &Client,
    chat_id: i64,
    access_hash: i64,
    is_channel: bool,
    message_id: i32,
) -> anyhow::Result<(tl::enums::MessageMedia, i32)> {
    let msg_input = vec![tl::enums::InputMessage::Id(tl::types::InputMessageId {
        id: message_id,
    })];

    let raw_messages = if is_channel {
        let request = tl::functions::channels::GetMessages {
            channel: tl::enums::InputChannel::Channel(tl::types::InputChannel {
                channel_id: chat_id,
                access_hash,
            }),
            id: msg_input,
        };
        let result = client
            .invoke(&request)
            .await
            .map_err(|e| anyhow::anyhow!("channels.getMessages: {}", e))?;
        extract_messages(result)
    } else {
        let request = tl::functions::messages::GetMessages { id: msg_input };
        let result = client
            .invoke(&request)
            .await
            .map_err(|e| anyhow::anyhow!("messages.getMessages: {}", e))?;
        extract_messages(result)
    };

    let raw_msg = raw_messages
        .into_iter()
        .find_map(|m| match m {
            tl::enums::Message::Message(msg) => Some(msg),
            _ => None,
        })
        .ok_or_else(|| anyhow::anyhow!("Message {} not found", message_id))?;

    let raw_media = raw_msg
        .media
        .ok_or_else(|| anyhow::anyhow!("Message {} has no media", message_id))?;

    Ok((raw_media, raw_msg.date))
}

const MAX_CHUNK_SIZE: i32 = 512 * 1024;
const FILE_MIGRATE_ERROR: i32 = 303;

fn auth_copied_dcs() -> &'static Arc<Mutex<Vec<i32>>> {
    static INSTANCE: OnceLock<Arc<Mutex<Vec<i32>>>> = OnceLock::new();
    INSTANCE.get_or_init(|| Arc::new(Mutex::new(Vec::new())))
}

pub async fn clear_auth_copied_dcs() {
    let mut copied = auth_copied_dcs().lock().await;
    copied.clear();
}

/// One `auth.exportAuthorization` + `auth.importAuthorization` round-trip
/// copying this session's authorization onto `target_dc_id`.
async fn export_and_import_auth(client: &Client, target_dc_id: i32) -> anyhow::Result<()> {
    let exported = match client
        .invoke(&tl::functions::auth::ExportAuthorization {
            dc_id: target_dc_id,
        })
        .await
    {
        Ok(tl::enums::auth::ExportedAuthorization::Authorization(exported)) => exported,
        Err(e) => {
            let err_str = e.to_string();
            if err_str.contains("DC_ID_INVALID") {
                tracing::warn!(
                    "[tg-dl] ExportAuthorization returned DC_ID_INVALID for DC {}, treating as home DC",
                    target_dc_id
                );
                super::auth::set_home_dc(target_dc_id);
                return Ok(());
            }
            return Err(anyhow::anyhow!(
                "ExportAuthorization to DC {}: {}",
                target_dc_id,
                e
            ));
        }
    };

    let _: tl::enums::auth::Authorization = client
        .invoke_in_dc(
            target_dc_id,
            &tl::functions::auth::ImportAuthorization {
                id: exported.id,
                bytes: exported.bytes,
            },
        )
        .await
        .map_err(|e| anyhow::anyhow!("ImportAuthorization on DC {}: {}", target_dc_id, e))?;
    Ok(())
}

async fn ensure_auth_on_dc(client: &Client, target_dc_id: i32) -> anyhow::Result<()> {
    {
        let copied = auth_copied_dcs().lock().await;
        if copied.contains(&target_dc_id) {
            return Ok(());
        }
    }

    let home_dc = super::auth::get_home_dc();
    if target_dc_id == home_dc {
        let mut copied = auth_copied_dcs().lock().await;
        if !copied.contains(&target_dc_id) {
            copied.push(target_dc_id);
        }
        return Ok(());
    }

    tracing::info!("[tg-dl] copying auth to DC {}", target_dc_id);

    // Session repair (item L): an `AUTH_BYTES_INVALID` from
    // auth.importAuthorization — the classic symptom after an unclean
    // shutdown — means the exported bytes were rejected (stale/replayed
    // export). Repair ONCE by re-running the whole export+import path with
    // fresh bytes. If the fresh import is rejected too, the session cannot
    // be repaired in place: surface the machine-readable
    // `session_needs_relogin` kind so the frontend can prompt a re-login
    // instead of the transfer/batch dying silently.
    match export_and_import_auth(client, target_dc_id).await {
        Ok(()) => {}
        Err(first_err) => {
            let first_str = first_err.to_string();
            if super::auth::classify_telegram_error(&first_str)
                != super::auth::TelegramErrorKind::AuthBytesInvalid
            {
                return Err(first_err);
            }
            tracing::warn!(
                "[tg-dl] AUTH_BYTES_INVALID importing auth on DC {}, attempting one repair with a fresh export: {}",
                target_dc_id,
                first_str
            );
            match export_and_import_auth(client, target_dc_id).await {
                Ok(()) => {
                    tracing::info!(
                        "[tg-dl] session repair succeeded for DC {} (fresh authorization import)",
                        target_dc_id
                    );
                }
                Err(second_err) => {
                    let second_str = second_err.to_string();
                    if super::auth::classify_telegram_error(&second_str)
                        == super::auth::TelegramErrorKind::AuthBytesInvalid
                    {
                        return Err(super::auth::session_needs_relogin_error(
                            &format!(
                                "Telegram session could not be repaired on DC {} (authorization import rejected twice)",
                                target_dc_id
                            ),
                            &second_str,
                        ));
                    }
                    return Err(second_err);
                }
            }
        }
    }

    let mut copied = auth_copied_dcs().lock().await;
    if !copied.contains(&target_dc_id) {
        copied.push(target_dc_id);
    }

    tracing::info!("[tg-dl] auth copied to DC {} successfully", target_dc_id);
    Ok(())
}

/// Where a download of `total` bytes may resume given `existing_len` bytes
/// already on disk (the `.tmp` partial). `upload.getFile` offsets must be
/// 1024-byte aligned, so the resume point is the existing length rounded
/// down to a 1024 boundary. Returns `None` when there is nothing usable to
/// resume from (empty, complete/oversized, or sub-block partial) and the
/// download must start from byte 0.
pub fn resume_offset(existing_len: u64, total: u64) -> Option<i64> {
    if existing_len == 0 || total == 0 || existing_len >= total {
        return None;
    }
    let aligned = existing_len - (existing_len % 1024);
    if aligned == 0 {
        None
    } else {
        Some(aligned as i64)
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn download_file(
    client: &Client,
    media: &MediaLocation,
    output_path: &Path,
    progress_tx: mpsc::Sender<libreget_core::models::progress::ProgressUpdate>,
    cancel_token: &CancellationToken,
    pause_gate: Option<&std::sync::Arc<crate::state::PauseGate>>,
) -> anyhow::Result<u64> {
    tracing::info!(
        "[tg-dl] starting download: size={}, dc={}, path={}",
        media.size,
        media.dc_id,
        output_path.display()
    );

    // A missing output folder (e.g. deleted by the user) is a transfer
    // error, never a panic or a silent success.
    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            return Err(anyhow::anyhow!(
                "Output folder no longer exists: {}",
                parent.display()
            ));
        }
    }

    let mut dc = media.dc_id;

    ensure_auth_on_dc(client, dc).await?;

    // Offset resume: keep a usable `.tmp` partial (left by a paused task or
    // an earlier failed attempt) and continue from its 1024-aligned length
    // via upload.getFile offsets instead of restarting the file.
    let existing_len = tokio::fs::metadata(output_path)
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    let resume_from = resume_offset(existing_len, media.size);
    let mut file = match resume_from {
        Some(aligned) => {
            use tokio::io::AsyncSeekExt;
            let mut f = tokio::fs::OpenOptions::new()
                .write(true)
                .open(output_path)
                .await
                .map_err(|e| {
                    anyhow::anyhow!(
                        "Failed to open partial file {} for resume: {}",
                        output_path.display(),
                        e
                    )
                })?;
            f.set_len(aligned as u64).await.map_err(|e| {
                anyhow::anyhow!(
                    "Failed to trim partial file {} for resume: {}",
                    output_path.display(),
                    e
                )
            })?;
            f.seek(std::io::SeekFrom::Start(aligned as u64))
                .await
                .map_err(|e| {
                    anyhow::anyhow!(
                        "Failed to seek in partial file {}: {}",
                        output_path.display(),
                        e
                    )
                })?;
            tracing::info!(
                "[tg-dl] resuming at offset {} (partial {} bytes, total {})",
                aligned,
                existing_len,
                media.size
            );
            f
        }
        None => tokio::fs::File::create(output_path).await.map_err(|e| {
            anyhow::anyhow!(
                "Failed to create file {} (the output folder may have been deleted): {}",
                output_path.display(),
                e
            )
        })?,
    };
    let mut downloaded: u64 = resume_from.map(|v| v as u64).unwrap_or(0);
    let mut offset: i64 = resume_from.unwrap_or(0);

    loop {
        if cancel_token.is_cancelled() {
            drop(file);
            let _ = tokio::fs::remove_file(output_path).await;
            return Err(anyhow::anyhow!("Download cancelled"));
        }

        // Pause gate: while paused, wait BEFORE fetching/writing the next
        // chunk — engine-side writes truly halt. Resuming continues this
        // same task at the current offset. Cancel while paused aborts.
        if let Some(gate) = pause_gate {
            if !gate.wait_if_paused(cancel_token).await {
                drop(file);
                let _ = tokio::fs::remove_file(output_path).await;
                return Err(anyhow::anyhow!("Download cancelled"));
            }
        }

        let request = tl::functions::upload::GetFile {
            precise: true,
            cdn_supported: false,
            location: media.location.clone(),
            offset,
            limit: MAX_CHUNK_SIZE,
        };

        match client.invoke_in_dc(dc, &request).await {
            Ok(tl::enums::upload::File::File(f)) => {
                if f.bytes.is_empty() {
                    break;
                }

                // Filesystem failures (folder deleted mid-download, disk
                // full, permissions) become a transfer error — never a
                // panic — and the partial file is KEPT so a later resume
                // can continue from it.
                if let Err(e) = file.write_all(&f.bytes).await {
                    return Err(anyhow::anyhow!(
                        "Failed to write to {} (the output folder may have been deleted): {}",
                        output_path.display(),
                        e
                    ));
                }
                downloaded += f.bytes.len() as u64;
                offset += MAX_CHUNK_SIZE as i64;

                if media.size > 0 {
                    let percent = (downloaded as f64 / media.size as f64) * 100.0;
                    let _ = progress_tx
                        .send(libreget_core::models::progress::ProgressUpdate::percent(
                            percent.min(100.0),
                        ))
                        .await;
                }

                if f.bytes.len() < MAX_CHUNK_SIZE as usize {
                    break;
                }
            }
            Ok(tl::enums::upload::File::CdnRedirect(_)) => {
                return Err(anyhow::anyhow!("CDN redirect not supported"));
            }
            Err(grammers_mtsender::InvocationError::Rpc(ref err))
                if err.name == "AUTH_KEY_UNREGISTERED" =>
            {
                let home_dc = super::auth::get_home_dc();
                if dc == home_dc {
                    drop(file);
                    let _ = tokio::fs::remove_file(output_path).await;
                    return Err(anyhow::anyhow!(
                        "Telegram session is unauthorized. Please log in again."
                    ));
                }
                tracing::warn!(
                    "[tg-dl] AUTH_KEY_UNREGISTERED on DC {}, re-copying auth",
                    dc
                );
                {
                    let mut copied = auth_copied_dcs().lock().await;
                    copied.retain(|&d| d != dc);
                }
                ensure_auth_on_dc(client, dc).await?;
                continue;
            }
            Err(grammers_mtsender::InvocationError::Rpc(ref err))
                if err.code == FILE_MIGRATE_ERROR =>
            {
                let new_dc = err.value.map(|v| v as i32).unwrap_or(dc);
                tracing::info!("[tg-dl] FILE_MIGRATE to DC {}", new_dc);
                dc = new_dc;
                ensure_auth_on_dc(client, dc).await?;
                continue;
            }
            Err(e) => {
                drop(file);
                let _ = tokio::fs::remove_file(output_path).await;
                return Err(anyhow::anyhow!("upload.getFile failed: {}", e));
            }
        }
    }

    file.flush().await.map_err(|e| {
        anyhow::anyhow!(
            "Failed to flush {} (the output folder may have been deleted): {}",
            output_path.display(),
            e
        )
    })?;
    tracing::info!("[tg-dl] download complete: {} bytes, dc={}", downloaded, dc);
    Ok(downloaded)
}

#[cfg(test)]
mod tests {
    use super::resume_offset;

    #[test]
    fn resume_offset_rules() {
        assert_eq!(resume_offset(0, 10_000), None, "nothing on disk");
        assert_eq!(resume_offset(10_000, 10_000), None, "already complete");
        assert_eq!(resume_offset(20_000, 10_000), None, "oversized partial");
        assert_eq!(
            resume_offset(500, 10_000),
            None,
            "sub-block partial restarts"
        );
        assert_eq!(resume_offset(1024, 10_000), Some(1024));
        assert_eq!(
            resume_offset(512 * 1024 + 37, 10_000_000),
            Some(512 * 1024),
            "unaligned tail is rounded down to the 1024 boundary"
        );
        assert_eq!(resume_offset(2048, 0), None, "unknown total size");
    }
}

pub async fn fetch_media_chunk(
    client: &Client,
    media: &MediaLocation,
    aligned_offset: i64,
    limit: i32,
) -> anyhow::Result<Vec<u8>> {
    let mut dc = media.dc_id;
    ensure_auth_on_dc(client, dc).await?;

    for _ in 0..3 {
        let request = tl::functions::upload::GetFile {
            precise: true,
            cdn_supported: false,
            location: media.location.clone(),
            offset: aligned_offset,
            limit,
        };

        match client.invoke_in_dc(dc, &request).await {
            Ok(tl::enums::upload::File::File(f)) => return Ok(f.bytes),
            Ok(tl::enums::upload::File::CdnRedirect(_)) => {
                return Err(anyhow::anyhow!("CDN redirect not supported"));
            }
            Err(grammers_mtsender::InvocationError::Rpc(ref err))
                if err.name == "AUTH_KEY_UNREGISTERED" =>
            {
                {
                    let mut copied = auth_copied_dcs().lock().await;
                    copied.retain(|&d| d != dc);
                }
                ensure_auth_on_dc(client, dc).await?;
            }
            Err(grammers_mtsender::InvocationError::Rpc(ref err))
                if err.code == FILE_MIGRATE_ERROR =>
            {
                let new_dc = err.value.map(|v| v as i32).unwrap_or(dc);
                dc = new_dc;
                ensure_auth_on_dc(client, dc).await?;
            }
            Err(e) => return Err(anyhow::anyhow!("upload.getFile failed: {}", e)),
        }
    }

    Err(anyhow::anyhow!("upload.getFile failed after retries"))
}
