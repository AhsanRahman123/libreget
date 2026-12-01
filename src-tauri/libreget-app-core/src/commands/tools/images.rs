use libreget_core::core::tools::{
    exif, icon_pack, image_compress, image_resize, image_sprite, image_stitch,
};

use super::{err, progress, VirtualDirTarget, VirtualSaveTarget};

#[tauri::command]
pub async fn tool_resize(
    app: tauri::AppHandle,
    mut opts: image_resize::ResizeOptions,
) -> Result<image_resize::ResizeResult, String> {
    let target = VirtualDirTarget::prepare(&opts.output_dir, true)?;
    if target.is_virtual() {
        opts.output_dir = target.local_str();
    }
    let mut res = image_resize::run(opts, progress(&app)).await.map_err(err)?;
    target.export_paths(&app, &mut res.outputs).await;
    target.cleanup();
    Ok(res)
}

// ── Metadados (img-exif) ───────────────────────────────────────────────

#[tauri::command]
pub async fn tool_exif_read(inputs: Vec<String>) -> Result<Vec<exif::ExifReport>, String> {
    tokio::task::spawn_blocking(move || exif::read_many(&inputs))
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn tool_exif_strip(
    app: tauri::AppHandle,
    mut opts: exif::StripOptions,
) -> Result<exif::StripResult, String> {
    if cfg!(target_os = "android") && opts.in_place && opts.output_dir.trim().is_empty() {
        // Android picked inputs are read-only cache copies of MediaStore/SAF docs,
        // so "in place" would vanish into app cache; export a stripped copy instead.
        opts.in_place = false;
    }
    let target = if opts.in_place {
        None
    } else {
        let t = VirtualDirTarget::prepare(&opts.output_dir, true)?;
        if t.is_virtual() {
            opts.output_dir = t.local_str();
        }
        Some(t)
    };
    let p = progress(&app);
    let mut res = tokio::task::spawn_blocking(move || exif::strip(&opts, &p))
        .await
        .map_err(err)?;
    if let Some(t) = target {
        for item in &mut res.items {
            t.export_opt_path(&app, &mut item.output).await;
        }
        t.cleanup();
    }
    Ok(res)
}

// ── Pacote de ícones (img-icon) ────────────────────────────────────────

#[tauri::command]
pub async fn tool_icon_pack(
    app: tauri::AppHandle,
    mut opts: icon_pack::IconOptions,
) -> Result<icon_pack::IconResult, String> {
    let target = VirtualDirTarget::prepare(&opts.output_dir, true)?;
    if target.is_virtual() {
        opts.output_dir = target.local_str();
    }
    let p = progress(&app);
    let mut res = tokio::task::spawn_blocking(move || icon_pack::run(&opts, &p))
        .await
        .map_err(err)?
        .map_err(err)?;
    if target.is_virtual() {
        for o in &mut res.outputs {
            o.path = target.export_file(&app, &o.path).await;
        }
        res.folder = target.dest_label();
        target.cleanup();
    }
    Ok(res)
}

// ── Comprimir para um tamanho (img-compress) ───────────────────────────

#[tauri::command]
pub async fn tool_img_compress(
    app: tauri::AppHandle,
    mut opts: image_compress::CompressOptions,
) -> Result<image_compress::CompressResult, String> {
    let target = if opts.dry_run {
        None
    } else {
        let t = VirtualDirTarget::prepare(&opts.output_dir, true)?;
        if t.is_virtual() {
            opts.output_dir = t.local_str();
        }
        Some(t)
    };
    let p = progress(&app);
    let mut res = tokio::task::spawn_blocking(move || image_compress::run(&opts, &p))
        .await
        .map_err(err)?;
    if let Some(t) = target {
        for item in &mut res.items {
            t.export_opt_path(&app, &mut item.output).await;
        }
        t.cleanup();
    }
    Ok(res)
}

// ── Costurar prints (img-stitch) ───────────────────────────────────────

#[tauri::command]
pub async fn tool_img_stitch(
    app: tauri::AppHandle,
    mut opts: image_stitch::StitchOptions,
) -> Result<image_stitch::StitchResult, String> {
    let ext = if opts.format.eq_ignore_ascii_case("jpeg") || opts.format.eq_ignore_ascii_case("jpg")
    {
        "jpg"
    } else {
        "png"
    };
    let save = VirtualSaveTarget::prepare(&opts.output, &format!("stitch.{ext}"))?;
    if save.is_virtual() {
        opts.output = save.local_str();
    }
    let p = progress(&app);
    let mut res = tokio::task::spawn_blocking(move || image_stitch::run(&opts, &p))
        .await
        .map_err(err)?
        .map_err(err)?;
    if save.is_virtual() {
        res.output = save.commit(&app).await?;
    }
    Ok(res)
}

// ── Spritesheet e lote (img-sprite) ────────────────────────────────────

#[tauri::command]
pub async fn tool_img_sprite(
    app: tauri::AppHandle,
    mut opts: image_sprite::SpriteOptions,
) -> Result<image_sprite::SpriteResult, String> {
    let target = VirtualDirTarget::prepare(&opts.output_dir, true)?;
    if target.is_virtual() {
        opts.output_dir = target.local_str();
    }
    let p = progress(&app);
    let mut res = tokio::task::spawn_blocking(move || image_sprite::run(&opts, &p))
        .await
        .map_err(err)?
        .map_err(err)?;
    if target.is_virtual() {
        target.export_paths(&app, &mut res.outputs).await;
        target.export_opt_path(&app, &mut res.sheet).await;
        target.export_opt_path(&app, &mut res.atlas).await;
        target.cleanup();
    }
    Ok(res)
}
