# Lemon Studio untuk Android

Port Android ini menjalankan antarmuka Rust, sesi proyek, plugin bawaan, dan mesin DSP yang sama dengan aplikasi
desktop. Aplikasi memakai Android NativeActivity, menggambar langsung ke native surface, dan mengeluarkan audio
melalui backend Android CPAL. Tidak menggunakan WebView. Dukungan Android masih eksperimental; antarmukanya
mempertahankan tata letak desktop dan paling nyaman pada tablet atau layar dalam posisi lanskap.

## Build APK

Persyaratan: Linux, Rust stable, JDK 17+, Android SDK Platform 35, Build Tools 35.0.0, dan NDK r27c.

```sh
sdkmanager 'platforms;android-35' 'build-tools;35.0.0' 'ndk;27.2.12479018'
cargo install cargo-apk --version 0.10.0 --locked
export ANDROID_HOME=/path/to/android-sdk
export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/27.2.12479018"
./scripts/build-android.sh
```

Hasil: `dist/android/lemonstudio-arm64-v8a.apk`, untuk Android 8.0 (API 26) atau lebih baru pada perangkat ARM64.
Untuk emulator x86_64:

```sh
./scripts/build-android.sh x86_64-linux-android
adb install -r dist/android/lemonstudio-x86_64.apk
adb shell am start -n app.lemonstudio.android/android.app.NativeActivity
```

Build lokal memakai kunci debug yang disimpan di cache pengguna. Untuk distribusi, set
`CARGO_APK_ANDROID_KEYSTORE` dan `CARGO_APK_ANDROID_KEYSTORE_PASSWORD` ke keystore milik Anda sebelum build.
Simpan kunci yang sama untuk pembaruan APK. Library native ditautkan dengan alignment 16 KB.

## Penggunaan

- Tampilan memenuhi layar hingga area notch, dengan status bar dan bilah navigasi disembunyikan. Geser dari tepi
  layar untuk menampilkan bilah sistem sementara. Mode fullscreen diterapkan kembali saat aplikasi mendapat fokus
  dan setelah keyboard ditutup.
- Ketuk untuk memilih dan mengaktifkan kontrol; geser satu jari untuk mengedit atau menyeret kontrol.
- Tahan selama 550 ms untuk membuka menu konteks; geser dua jari untuk menggulir.
- Mouse USB/Bluetooth dan keyboard fisik juga didukung. Tombol Kembali menutup menu atau dialog aktif.
- Saat aplikasi kehilangan fokus, salinan pemulihan proyek yang belum disimpan ditulis ke penyimpanan privat.
  Saat aktivitas dihentikan sementara, perangkat audio dan native surface dilepas. Salinan pemulihan dibuka pada
  peluncuran berikutnya. Tetap simpan proyek melalui menu File.

Settings dan salinan pemulihan ada di direktori privat aplikasi. Proyek, sampel, dan ekspor dapat disimpan di folder
files milik aplikasi: `/sdcard/Android/data/app.lemonstudio.android/files/`. Folder `Projects`, `Samples`, dan `Exports`
dibuat saat aplikasi pertama dijalankan. Dialog file bawaan dimulai dari direktori ini. Contoh transfer melalui USB:

```sh
adb push /path/to/sample.wav /sdcard/Android/data/app.lemonstudio.android/files/Samples/
adb pull /sdcard/Android/data/app.lemonstudio.android/files/Projects/ ./Projects/
```

## Kinerja tampilan

Render menargetkan 60 FPS dan mengikuti vsync Android melalui Choreographer. Jendela meminta refresh rate 60 Hz;
Android tetap menentukan mode layar yang tersedia. Waktu menggambar termasuk dalam anggaran frame 16,67 ms,
dan frame yang terlambat dilewati tanpa menjalankan tumpukan frame susulan.

Canvas dipertahankan antar-frame. Hanya area yang berubah yang digambar ulang, termasuk area yang dipindahkan
saat menggulir. Versi Android 0.0.2 menampilkan canvas melalui tekstur OpenGL ES 2. Pada layar besar, sisi pendek
canvas dibatasi 720 piksel dan sisi panjang 1600 piksel; GPU memperbesarnya ke ukuran layar penuh. Ini mengurangi
beban rasterisasi CPU, dengan kemungkinan teks tampak sedikit lebih lembut. Pada layar 2400×1080, canvas menjadi
1600×720 (sekitar 56% lebih sedikit piksel); ini perhitungan ukuran, bukan pengukuran kenaikan FPS.

Gerakan jendela, resize, dan scroll digabung per frame. Event untuk menggambar, menghapus, dan memainkan nada
tetap diteruskan. Drag dimulai dari kontrol yang pertama ditekan, posisi akhir diterapkan sebelum jari dilepas, dan
frame tanpa perubahan melewati upload/present. Mode fullscreen dan notch tetap aktif. Bila GPU gagal diinisialisasi
atau menampilkan frame, aplikasi kembali ke native buffer pada resolusi asli.

60 FPS adalah target, belum hasil pengukuran pada HP. Kelancaran tetap bergantung pada perangkat dan beban proyek.
Pengujian sentuhan dan kelancaran versi ini dilakukan langsung oleh pengguna pada perangkatnya.

## Jalur audio Android

Versi 0.0.5 memperbaiki regresi suara pada sampler kosong setelah registrasi plugin diaktifkan. Sebelumnya engine
memberi channel kosong nada pluck bawaan; setelah Lemon Sampler mengambil alih, plugin tidak mempunyai sampel dan
mengeluarkan diam. Port sampler Android kini memakai nada bawaan yang sama sebagai sumber di dalam plugin.
Nada melewati envelope, filter, volume channel, dan efek mixer sebenarnya. Jalur file tetap kosong; audio clip kosong
tetap diam, file yang gagal dibuka tidak diganti nada, dan memuat sampel mengganti sumber itu seperti biasa.

Output AAudio mencoba format/buffer yang dipilih terlebih dahulu. Bila ditolak, output mencoba buffer bawaan serta
stereo/mono F32 atau I16 pada rate yang diminta, 48 kHz, dan 44,1 kHz. Output mono mencampur L dan R agar channel yang
di-pan ke kanan tidak hilang. Konfigurasi yang benar-benar berhasil dibuka
diteruskan ke engine dan aktivasi plugin. Factory plugin dibaca saat startup; instance DSP dibuat dan diaktifkan
saat diperlukan, dimasukkan ke daftar instrumen/efek transport, lalu diproses oleh feeder audio. Kegagalan memuat
state awal plugin sekarang dilaporkan pada Android, sehingga tidak dianggap berhasil dengan state lain.

Activity mengatur tombol volume ke media dan meminta audio focus dengan atribut media/musik saat aktif. Focus
dilepas saat suspend dan diminta kembali saat aplikasi mendapat fokus. Log Android mencatat konfigurasi output
yang berhasil/gagal, aktivasi plugin, dan kesalahan transport; tidak ada audio pemeriksaan yang diputar otomatis.
Seluruh 28 factory tetap diperiksa keberadaannya dalam native library APK saat packaging. Ini pemeriksaan build,
bukan pengujian hasil DSP atau speaker HP; runtime dan suara diuji pengguna pada perangkatnya.

## Batas dukungan

Versi 0.0.4 memperbaiki startup registrasi plugin yang terlewat pada 0.0.3. Seluruh 28 plugin bawaan didaftarkan
melalui paket lokal `vendor/android-plugins` sebelum proyek awal atau recovery dibuka. Editor memakai port Android
yang ditambahkan pada 0.0.3. DSP dan editor setiap plugin berada di native library dalam APK; tidak perlu unduhan
atau scan folder plugin desktop. Menu Scan memperbarui registrasi paket APK sambil mempertahankan instance aktif.
Settings > Plugins menampilkan jumlah plugin paket, termasuk berapa yang dipilih Show.

Katalog APK berada pada `assets/vendor/plugins/catalog.json`. Katalog dan metadata per plugin dipasang ke folder
privat aplikasi `files/Lemon Studio/vendor/plugins/`; keterangan baris plugin menampilkan jalurnya. JSON merupakan
identitas factory bawaan, bukan file plugin desktop. Build gagal jika katalog tidak mencakup semua factory plugin
di source. Setelah packaging, script build memeriksa katalog dan keberadaan ID seluruh plugin di native library APK.

Ketuk nama channel untuk instrumen; pada mixer, pilih slot efek untuk menambahkan atau membuka efeknya.
Knob dan node grafik mengikuti sentuhan; tahan knob tanpa digeser selama 550 ms untuk menu parameter.
Geser dua jari untuk menggulir daftar/menu plugin. Tombol gear menampilkan halaman dan kontrol tambahan,
sedangkan Presets dan panah di judul memilih preset bawaan. Editor menyesuaikan ukuran agar masuk ke workspace.

- Instrumen: Lemon Sampler, Lemon Trio, Citrus, Smith, Lemon Slicer, Lemon Drum Sampler, dan Lemon SoundFont.
- Efek: Lemon Parametric EQ, Pulp Filter, Press, Lemon Limiter, Lemon Reverb, Lemon Delay, Lemon Soft Clipper,
  Lemon Fast Distortion, Lemon Balance, Lemon Stereo Enhancer, Lemon Transient Processor, Lemon Chorus,
  Lemon Stereo Shaper, Lemon Filter, Tesla, Lemon Flanger, Lemon Phaser, Lemon Peak Controller,
  Lemon Formula Controller, Lemon Vocoder, dan Lemon Drop.

Editor sampel menyediakan pemilih file di dalam aplikasi, dimulai dari folder files aplikasi. Salin audio dan
SoundFont milik Anda ke folder Samples. File SF2 dan sampel dari paket komersial tidak disertakan.
Visualisasi Lemon Drop tersedia di editornya; jendela overlay desktop terpisah belum tersedia pada Android.

Plugin desktop VST2/VST3/FL native, ASIO, port MIDI sistem, RPC, dan ekspor MP3/OGG tidak diaktifkan.
Ekspor WAV dan FLAC tersedia. Perekaman mikrofon
dan pemilih dokumen Android (SAF) belum diintegrasikan; akses file saat ini melalui folder aplikasi. APK tidak
meminta izin mikrofon atau akses menyeluruh ke penyimpanan. Input teks dari IME tergantung dukungan NativeActivity;
keyboard fisik dapat digunakan untuk seluruh pengeditan teks.

Kompilasi APK dan verifikasi tanda tangan tidak menggantikan pengujian audio, sentuhan, dan siklus hidup di perangkat
Android fisik.

## Validasi build ini

APK ARM64 dibuat dengan profil `android` dan kunci lokal yang sama agar dapat dipasang sebagai pembaruan.
Versi aplikasi 0.0.5 memperbaiki jalur sampler kosong dan output/focus audio Android, mempertahankan paket vendor
dari 0.0.4, editor dari 0.0.3, serta renderer dari 0.0.2.
Versi dapat dilihat melalui Info aplikasi Android.
Pengukuran FPS dan pengujian runtime versi ini diserahkan kepada pengguna pada perangkat fisik.
