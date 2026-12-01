# LibreGet Android Builds & Release Signing

## Prerequisites
- Rust `1.97.0` with targets `aarch64-linux-android`, `armv7-linux-androideabi`, `i686-linux-android`, `x86_64-linux-android`
- Android SDK Platform 35+, Build-Tools 35.0.0+, NDK `27.2.12479018`, JDK 17
- Frontend built with `pnpm build` (handled automatically by Tauri CLI `beforeBuildCommand`)

## Local Builds

### Split-ABI Debug APK (arm64)
```bash
pnpm --dir android exec tauri android build --apk --debug --split-per-abi --target aarch64
```

### Signed Release APKs & Play App Bundle (AAB)
1. Generate an upload/release keystore (keep outside git; `.jks`, `.keystore`, `.p12`, `.pem`, and `keystore.properties` are gitignored):
   ```bash
   keytool -genkeypair -v -keystore android/libreget-release.jks -alias libreget -keyalg RSA -keysize 4096 -validity 10000
   ```
2. Copy [`android/gen/android/keystore.properties.example`](gen/android/keystore.properties.example) to `android/gen/android/keystore.properties` (or `android/keystore.properties`) and fill in your credentials.
3. Build split-ABI APKs (recommended for GitHub Releases — keeps per-arch APKs free of unused ABI `.so` payloads), universal APK, and Play App Bundle (`.aab`):
   ```bash
   (cd android && ../node_modules/.bin/tauri android build --apk --split-per-abi --target aarch64 armv7)
   (cd android && ../node_modules/.bin/tauri android build --apk --target aarch64 armv7)
   (cd android && ../node_modules/.bin/tauri android build --aab --target aarch64 armv7)
   ```

## In-App Updates (Sideloaded APKs)
- Sideloaded builds query GitHub Releases (`releases/latest`), pick the matching split-ABI (or universal) `.apk` asset, stream it into `app_cache_dir/updates/`, and launch the Android package installer via `FileProvider` (`${applicationId}.fileprovider`).
- Google Play installs (`installingPackageName == "com.android.vending"`) automatically disable self-update. For Play Store distribution without `REQUEST_INSTALL_PACKAGES` in the manifest, remove that permission from `android/gen/android/app/src/main/AndroidManifest.xml` on the Play release artifact.

## GitHub Actions Release Secrets
Configure these repository secrets in **Settings → Secrets and variables → Actions** to attach signed Android APKs and `.aab` bundles during tagged releases (`.github/workflows/release.yml`):
- `ANDROID_KEYSTORE_BASE64`: Base64-encoded `.jks` keystore (`base64 -w0 libreget-release.jks`)
- `ANDROID_KEYSTORE_PASSWORD`: Keystore store password
- `ANDROID_KEY_ALIAS`: Key alias inside the keystore (e.g., `libreget`)
- `ANDROID_KEY_PASSWORD`: Key password (optional if identical to `ANDROID_KEYSTORE_PASSWORD`)

Verify signatures locally or in CI with:
```bash
apksigner verify --print-certs android/gen/android/app/build/outputs/apk/arm64/release/app-arm64-release.apk
```

## Versioning
`pnpm version:set <major|minor|patch|X.Y.Z>` automatically synchronizes `android/Cargo.toml`, `android/Cargo.lock`, `android/tauri.conf.json`, and `android/gen/android/app/tauri.properties` (`versionName` + `versionCode = major * 1_000_000 + minor * 1_000 + patch`).
