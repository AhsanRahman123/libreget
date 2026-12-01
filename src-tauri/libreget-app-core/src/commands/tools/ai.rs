use libreget_core::core::tools::{ai_keys, ai_tokens, arxiv, ollama, pricing, usage};

use super::{err, progress, VirtualDirTarget};

#[tauri::command]
pub async fn tool_ollama_status(host: Option<String>) -> ollama::OllamaStatus {
    ollama::status(host.as_deref().unwrap_or("")).await
}

#[tauri::command]
pub fn tool_ollama_recommended() -> Vec<ollama::Recommended> {
    ollama::recommended()
}

#[tauri::command]
pub async fn tool_ollama_pull(
    app: tauri::AppHandle,
    host: Option<String>,
    name: String,
) -> Result<(), String> {
    ollama::pull(host.as_deref().unwrap_or(""), &name, progress(&app))
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn tool_ollama_delete(host: Option<String>, name: String) -> Result<(), String> {
    ollama::delete(host.as_deref().unwrap_or(""), &name)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn tool_pricing_info(force: Option<bool>) -> Result<pricing::PricingInfo, String> {
    pricing::info(force.unwrap_or(false)).await.map_err(err)
}

#[tauri::command]
pub async fn tool_pricing_search(
    query: String,
    mode: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<pricing::ModelPrice>, String> {
    pricing::search(&query, mode.as_deref().unwrap_or(""), limit.unwrap_or(60))
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn tool_pricing_for(model: String) -> Option<pricing::ModelPrice> {
    pricing::price_for(&model).await
}

#[tauri::command]
pub async fn tool_usage_report(days: Option<u32>) -> usage::UsageReport {
    usage::report(days.unwrap_or(30)).await
}

#[tauri::command]
pub fn tool_usage_clear() -> Result<(), String> {
    usage::clear().map_err(err)
}

// ── Chaves de API (estudo 24) ──

#[tauri::command]
pub fn tool_keys_kinds() -> Vec<ai_keys::KindView> {
    ai_keys::kinds_view()
}

#[tauri::command]
pub fn tool_keys_list() -> Vec<ai_keys::KeyView> {
    ai_keys::list()
}

#[tauri::command]
pub fn tool_keys_save(entry: ai_keys::KeyEntry) -> Result<ai_keys::KeyView, String> {
    ai_keys::upsert(entry).map_err(err)
}

#[tauri::command]
pub fn tool_keys_delete(id: String) -> Result<(), String> {
    ai_keys::delete(&id).map_err(err)
}

#[tauri::command]
pub async fn tool_keys_test(id: String) -> Result<ai_keys::KeyView, String> {
    ai_keys::test(&id).await.map_err(err)
}

#[tauri::command]
pub async fn tool_keys_balance(id: String) -> Result<ai_keys::KeyView, String> {
    ai_keys::balance(&id).await.map_err(err)
}

#[tauri::command]
pub async fn tool_keys_models(entry: ai_keys::KeyEntry) -> Result<Vec<String>, String> {
    // Chave salva: a UI manda `key` vazia e o id; buscamos o segredo aqui.
    let e = if entry.key.is_empty() && !entry.id.is_empty() {
        ai_keys::entry_with_secret(&entry.id).map_err(err)?
    } else {
        entry
    };
    ai_keys::models(&e).await.map_err(err)
}

#[tauri::command]
pub fn tool_keys_export(format: String, ids: Vec<String>) -> Result<String, String> {
    ai_keys::export(&format, &ids).map_err(err)
}

#[tauri::command]
pub fn tool_keys_use(id: String) -> Result<(), String> {
    ai_keys::use_in_app(&id).map_err(err)
}

// ── Contagem de tokens e custo por modelo (estende ai-prices) ──

/// As famílias de tokenizador que a heurística conhece, com o fator de cada uma.
#[tauri::command]
pub fn tool_tokens_families() -> Vec<ai_tokens::Family> {
    ai_tokens::FAMILIES.to_vec()
}

/// Modelos comparados quando a UI não escolhe nenhum.
#[tauri::command]
pub fn tool_tokens_default_models() -> Vec<String> {
    ai_tokens::DEFAULT_MODELS
        .iter()
        .map(|s| s.to_string())
        .collect()
}

/// Só a contagem (sem tabela de preços e sem rede).
#[tauri::command]
pub async fn tool_tokens_count(
    app: tauri::AppHandle,
    opts: ai_tokens::Options,
) -> Result<ai_tokens::Report, String> {
    let p = progress(&app);
    tokio::task::spawn_blocking(move || ai_tokens::count(&opts, &p))
        .await
        .map_err(err)?
        .map_err(err)
}

/// Contagem estimada + custo por modelo. O número é sempre estimativa:
/// `margin_pct` e `estimated` vêm no resultado para a UI dizer isso.
#[tauri::command]
pub async fn tool_tokens_cost(
    app: tauri::AppHandle,
    opts: ai_tokens::Options,
) -> Result<ai_tokens::Report, String> {
    ai_tokens::run(opts, progress(&app)).await.map_err(err)
}

// ── arXiv → Markdown ──

#[tauri::command]
pub async fn tool_arxiv_md(
    app: tauri::AppHandle,
    mut opts: arxiv::Options,
) -> Result<arxiv::ArxivDoc, String> {
    let target = if opts.save {
        let t = VirtualDirTarget::prepare(&opts.output_dir, true)?;
        if t.is_virtual() {
            opts.output_dir = t.local_str();
        }
        Some(t)
    } else {
        None
    };
    let mut doc = arxiv::fetch(opts, progress(&app)).await.map_err(err)?;
    if let Some(t) = target {
        t.export_opt_path(&app, &mut doc.path).await;
        t.cleanup();
    }
    Ok(doc)
}
