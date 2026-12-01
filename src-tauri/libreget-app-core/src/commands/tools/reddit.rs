//! Comandos da categoria Reddit. Tudo conteúdo público: baixar a mídia de um
//! post (vídeo do v.redd.it com áudio, galeria, imagem, link de fora),
//! arquivar uma thread inteira com os comentários e ler o export oficial de
//! dados do usuário (esse último sem tocar na rede).

use libreget_core::core::tools::reddit::{download, gdpr, thread};

use super::{err, progress, VirtualDirTarget};

const DOMAIN: &str = "reddit.com";

/// Cookies da conta escolhida no gerenciador (None = `_default`). O Reddit
/// passou a responder 403 em todo `.json` anônimo; com a sessão da extensão
/// ele responde como responde ao navegador do usuário, e o desafio de
/// JavaScript da porta de entrada vira só a rede de segurança de quem não
/// capturou cookie nenhum.
fn session_of(slug: Option<&str>) -> Option<String> {
    let slug = slug.unwrap_or("_default");
    let content = crate::cookies::storage::read_account_file(DOMAIN, slug).ok()?;
    if content.trim().is_empty() {
        return None;
    }
    crate::cookies::touch_last_used(DOMAIN, slug);
    Some(content)
}

#[tauri::command]
pub async fn tool_rd_download(
    app: tauri::AppHandle,
    mut opts: download::Options,
) -> Result<download::DownloadResult, String> {
    let target = VirtualDirTarget::prepare(&opts.dest, true)?;
    if target.is_virtual() {
        opts.dest = target.local_str();
    }
    opts.session_netscape = session_of(opts.account_slug.as_deref());
    let mut res = download::run(&opts, progress(&app)).await.map_err(err)?;
    if target.is_virtual() {
        target.export_paths(&app, &mut res.files).await;
        res.dest = target.dest_label();
        target.cleanup();
    }
    Ok(res)
}

#[tauri::command]
pub async fn tool_rd_thread(
    app: tauri::AppHandle,
    mut opts: thread::Options,
) -> Result<thread::ThreadResult, String> {
    let target = VirtualDirTarget::prepare(&opts.dest, true)?;
    if target.is_virtual() {
        opts.dest = target.local_str();
    }
    opts.session_netscape = session_of(opts.account_slug.as_deref());
    let mut res = thread::run(&opts, progress(&app)).await.map_err(err)?;
    if target.is_virtual() {
        target.export_paths(&app, &mut res.files).await;
        res.dest = target.dest_label();
        target.cleanup();
    }
    Ok(res)
}

#[tauri::command]
pub async fn tool_rd_gdpr(
    app: tauri::AppHandle,
    mut opts: gdpr::Options,
) -> Result<gdpr::GdprResult, String> {
    let target = opts
        .export_dir
        .as_deref()
        .filter(|d| !d.trim().is_empty())
        .map(|d| VirtualDirTarget::prepare(d, true))
        .transpose()?;
    if let Some(ref t) = target {
        if t.is_virtual() {
            opts.export_dir = Some(t.local_str());
        }
    }
    let p = progress(&app);
    let mut res = tokio::task::spawn_blocking(move || gdpr::run(&opts, &p))
        .await
        .map_err(err)?
        .map_err(err)?;
    if let Some(t) = target {
        t.export_paths(&app, &mut res.exported).await;
        t.cleanup();
    }
    Ok(res)
}
