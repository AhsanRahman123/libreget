//! Comandos da categoria Vimeo: vídeo privado/unlisted (link com hash ou
//! senha que o usuário já tem) e backup em lote de showcase, álbum e canal.
//!
//! A sessão do gerenciador de cookies entra aqui e só aqui — o front nunca
//! manda cookie, e a senha nunca volta em nada que o front receba.

use libreget_core::core::tools::vimeo;

use super::{err, progress, VirtualDirTarget};

const DOMAIN: &str = "vimeo.com";

/// Cookies da conta escolhida no gerenciador (None = `_default`). Sem sessão
/// o Vimeo só entrega o que é público; com ela, o showcase e o vídeo que só a
/// conta do usuário vê passam a abrir.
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
pub async fn tool_vm_list(
    app: tauri::AppHandle,
    opts: vimeo::ListOptions,
) -> Result<vimeo::Listing, String> {
    let mut opts = opts;
    opts.session_netscape = session_of(opts.account_slug.as_deref());
    vimeo::list(&opts, &progress(&app)).await.map_err(err)
}

#[tauri::command]
pub async fn tool_vm_showcase(
    app: tauri::AppHandle,
    mut opts: vimeo::BackupOptions,
) -> Result<vimeo::BackupResult, String> {
    let target = VirtualDirTarget::prepare(&opts.dest, true)?;
    if target.is_virtual() {
        opts.dest = target.local_str();
    }
    opts.session_netscape = session_of(opts.account_slug.as_deref());
    let mut res = vimeo::backup(&opts, &progress(&app)).await.map_err(err)?;
    if target.is_virtual() {
        let map = target.export_all_and_map(&app).await;
        for item in &mut res.items {
            if let Some(f) = item.file.as_mut() {
                if let Some(u) = map.get(f) {
                    *f = u.clone();
                }
            }
        }
        res.dest = target.dest_label();
        target.cleanup();
    }
    Ok(res)
}

#[tauri::command]
pub async fn tool_vm_private(
    app: tauri::AppHandle,
    mut opts: vimeo::PrivateOptions,
) -> Result<vimeo::PrivateResult, String> {
    let target = VirtualDirTarget::prepare(&opts.dest, true)?;
    if target.is_virtual() {
        opts.dest = target.local_str();
    }
    opts.session_netscape = session_of(opts.account_slug.as_deref());
    let mut res = vimeo::private(&opts, &progress(&app)).await.map_err(err)?;
    target.export_opt_path(&app, &mut res.file).await;
    target.cleanup();
    Ok(res)
}
