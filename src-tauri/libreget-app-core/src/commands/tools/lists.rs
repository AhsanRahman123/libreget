//! Comandos da categoria Listas: exportar diário e estante do Letterboxd, do
//! Trakt e do Goodreads, e juntar tudo numa linha do tempo só.
//!
//! Letterboxd e Goodreads não têm API pública — o caminho é a sessão que a
//! extensão capturou, cada um no seu bucket de cookie. O Trakt tem API
//! oficial e usa o device flow, com credenciais que o próprio usuário cria.

use libreget_core::core::tools::lists::{goodreads, letterboxd, merge, trakt};

use super::{err, progress, VirtualDirTarget};

/// Cookies da conta escolhida no gerenciador (None = `_default`).
fn session_of(domain: &str, slug: Option<&str>) -> Option<String> {
    let slug = slug.unwrap_or("_default");
    let content = crate::cookies::storage::read_account_file(domain, slug).ok()?;
    if content.trim().is_empty() {
        return None;
    }
    crate::cookies::touch_last_used(domain, slug);
    Some(content)
}

/// Se existe sessão salva para o domínio, para a UI dizer se está logado
/// antes de o usuário apertar qualquer botão.
#[tauri::command]
pub fn tool_lists_session(domain: String, account_slug: Option<String>) -> bool {
    let domain = match domain.as_str() {
        "goodreads" | "goodreads.com" => goodreads::DOMAIN,
        _ => letterboxd::DOMAIN,
    };
    session_of(domain, account_slug.as_deref()).is_some()
}

// ── Letterboxd ──────────────────────────────────────────────────────────

#[tauri::command]
pub async fn tool_lb_export(
    app: tauri::AppHandle,
    mut opts: letterboxd::Options,
) -> Result<letterboxd::ExportResult, String> {
    let target = VirtualDirTarget::prepare(&opts.dest, true)?;
    if target.is_virtual() {
        opts.dest = target.local_str();
    }
    opts.session_netscape = session_of(letterboxd::DOMAIN, opts.account_slug.as_deref());
    let mut res = letterboxd::run(&opts, progress(&app)).await.map_err(err)?;
    if target.is_virtual() {
        target.export_paths(&app, &mut res.files).await;
        res.dest = target.dest_label();
        target.cleanup();
    }
    Ok(res)
}

// ── Trakt ───────────────────────────────────────────────────────────────

#[tauri::command]
pub fn tool_trakt_creds() -> trakt::CredsView {
    trakt::creds_view()
}

#[tauri::command]
pub fn tool_trakt_save_app(
    client_id: String,
    client_secret: String,
) -> Result<trakt::CredsView, String> {
    trakt::save_app(&client_id, &client_secret).map_err(err)
}

#[tauri::command]
pub fn tool_trakt_disconnect(forget: bool) -> Result<trakt::CredsView, String> {
    if forget {
        trakt::forget().map_err(err)
    } else {
        trakt::disconnect().map_err(err)
    }
}

/// Passo 1 do device flow: o código que o usuário digita no site.
#[tauri::command]
pub async fn tool_trakt_device_code() -> Result<trakt::DeviceCode, String> {
    trakt::device_code().await.map_err(err)
}

/// Passo 2: espera o usuário liberar o acesso e guarda o token.
#[tauri::command]
pub async fn tool_trakt_connect(
    app: tauri::AppHandle,
    code: trakt::DeviceCode,
) -> Result<trakt::ConnectResult, String> {
    trakt::wait_for_token(&code, progress(&app))
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn tool_trakt_export(
    app: tauri::AppHandle,
    mut opts: trakt::Options,
) -> Result<trakt::ExportResult, String> {
    let target = VirtualDirTarget::prepare(&opts.dest, true)?;
    if target.is_virtual() {
        opts.dest = target.local_str();
    }
    let mut res = trakt::run(&opts, progress(&app)).await.map_err(err)?;
    if target.is_virtual() {
        target.export_paths(&app, &mut res.files).await;
        res.dest = target.dest_label();
        target.cleanup();
    }
    Ok(res)
}

// ── Goodreads ───────────────────────────────────────────────────────────

#[tauri::command]
pub async fn tool_gr_export(
    app: tauri::AppHandle,
    mut opts: goodreads::Options,
) -> Result<goodreads::ExportResult, String> {
    let target = VirtualDirTarget::prepare(&opts.dest, true)?;
    if target.is_virtual() {
        opts.dest = target.local_str();
    }
    opts.session_netscape = session_of(goodreads::DOMAIN, opts.account_slug.as_deref());
    let mut res = goodreads::run(&opts, progress(&app)).await.map_err(err)?;
    if target.is_virtual() {
        target.export_paths(&app, &mut res.files).await;
        res.dest = target.dest_label();
        target.cleanup();
    }
    Ok(res)
}

// ── Diário único ────────────────────────────────────────────────────────

#[tauri::command]
pub async fn tool_media_diary(
    app: tauri::AppHandle,
    mut opts: merge::Options,
) -> Result<merge::MergeResult, String> {
    let target = VirtualDirTarget::prepare(&opts.dest, true)?;
    if target.is_virtual() {
        opts.dest = target.local_str();
    }
    let p = progress(&app);
    let mut res = tokio::task::spawn_blocking(move || merge::run(&opts, &p))
        .await
        .map_err(err)?
        .map_err(err)?;
    if target.is_virtual() {
        target.export_paths(&app, &mut res.files).await;
        res.dest = target.dest_label();
        target.cleanup();
    }
    Ok(res)
}
