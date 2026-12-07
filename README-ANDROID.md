# Lemon Studio Android — source 0.0.5

Folder ini berisi salinan source yang menghasilkan APK 0.0.5, yang sudah dikonfirmasi pengguna berfungsi pada HP.
Seluruh workspace Rust, source 28 plugin bawaan, port editor Android, renderer fullscreen, perbaikan audio, aset,
lisensi, serta dependensi Rust dari `Cargo.lock` disertakan. Folder ini dapat dipindahkan tanpa folder
`/root/Lemon-Studio` asal. Detail implementasi dan batas dukungan ada di [docs/android.md](docs/android.md).

## Build pada server ini

Toolchain sudah tersedia pada server tempat folder ini dibuat:

```bash
cd /root/Lemon-Studio-Android
./build-android.sh
```

Hasil APK ARM64: `dist/android/lemonstudio-arm64-v8a.apk`.
APK 0.0.5 yang sudah berfungsi juga disertakan di folder tersebut. Hasil build berikutnya akan menggantikannya.
Build tidak menjalankan aplikasi, emulator, atau pengujian audio.

## Persiapan pada mesin Linux lain

Gunakan Rust melalui rustup, JDK 17+, Python 3, Android SDK Platform 35, Build Tools 35.0.0,
dan Android NDK `27.2.12479018` (r27c). Build asal menggunakan Rust `1.100.1` dan `cargo-apk` `0.10.0`.
Pada Debian/Ubuntu, sediakan juga `build-essential`, `pkg-config`, dan `libclang-dev`.

Pasang target dan packager setelah Rust tersedia:

```bash
rustup target add aarch64-linux-android
cargo install cargo-apk --version 0.10.0 --locked
sdkmanager 'platforms;android-35' 'build-tools;35.0.0' 'ndk;27.2.12479018'
```

Lalu tentukan lokasi SDK milik mesin itu dan build dari folder project:

```bash
export ANDROID_HOME=/lokasi/android-sdk
export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/27.2.12479018"
./build-android.sh
```

Instalasi toolchain/SDK memerlukan unduhan bila belum tersedia. Dependensi aplikasi Rust sudah berada di
`vendor/cargo/` dan `vendor/cargo-git/`; `.cargo/config.toml` mengarah ke folder lokal tersebut.
Skrip utama mengaktifkan mode offline Cargo untuk build aplikasi. Pertahankan `Cargo.lock` dan kedua folder vendor.
Paket plugin lokal aplikasi berada di `vendor/android-plugins/`, dengan source DSP/editor di `plugins/`.

## Penandatanganan dan pembaruan

`signing/debug.keystore` adalah kunci debug lokal yang sama dengan APK yang sudah terpasang. Skrip utama memakai
kunci itu secara otomatis. Password keystore debug ini: `android`.
Simpan folder `signing/` bersama cadangan lokal agar pembaruan tetap ditandatangani dengan kunci yang sama.
Folder ini diabaikan oleh Git. Jangan mengganti kunci saat memperbarui instalasi yang sudah ada.

Package aplikasi: `app.lemonstudio.android`, versi `0.0.5`, version code `16777221`.
Jika hendak memasang build versi selanjutnya, naikkan `version` di `crates/lemonstudio-android/Cargo.toml`.
Kunci lain dapat dipilih secara eksplisit melalui `CARGO_APK_ANDROID_KEYSTORE` dan
`CARGO_APK_ANDROID_KEYSTORE_PASSWORD`.

## Isi penting

- `crates/lemonstudio-android/`: NativeActivity, tampilan, input sentuh, audio focus, dan editor Android.
- `crates/os-session/`, `crates/os-engine/`, `crates/os-clap/`: sesi, output audio, mixer, dan host DSP plugin.
- `plugins/`: seluruh source plugin, termasuk perbaikan Lemon Sampler kosong.
- `vendor/android-plugins/`: registrasi 7 instrumen dan 21 efek bawaan APK.
- `vendor/cargo/`, `vendor/cargo-git/`: dependensi Rust sesuai lockfile, termasuk source Git yang dipakai build asal.
- `scripts/build-android.sh`, `scripts/verify-android-plugins.py`: packaging dan pemeriksaan factory plugin dalam APK.
- `SOURCE-0.0.5.sha256`: checksum file asal yang disalin, selain konfigurasi bundel lokal yang disesuaikan.
- `dist/android/`: APK hasil build dan checksumnya.

Cache kompilasi `target/` dan riwayat `.git/` tidak disertakan. Build pertama di lokasi baru akan mengompilasi ulang.
