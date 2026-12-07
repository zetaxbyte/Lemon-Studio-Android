# Plugin vendor Android

Paket lokal ini mendaftarkan seluruh 28 plugin bawaan: 7 instrumen dan 21 efek. `catalog.json` menjadi sumber
registrasi; build menghasilkan referensi ke factory `LINKED_CLAP_ENTRY` masing-masing plugin. Implementasi DSP,
preset bawaan, dan editor sentuh ditautkan ke `liblemonstudio_android.so` di APK. Source tetap menggunakan
`../../plugins/`, sehingga perbaikan plugin berlaku juga pada port Android.

Katalog harus mencakup setiap factory di `plugins/`; plugin yang tertinggal menggagalkan build. Katalog juga
dikemas pada `assets/vendor/plugins/catalog.json`. Saat startup, aplikasi menyimpan katalog dan metadata per
plugin di folder privat `Lemon Studio/vendor/plugins/`, kemudian memuat factory sebelum membuka proyek.
Metadata JSON mengidentifikasi factory dalam APK; file itu bukan modul `.clap` yang perlu dipindai atau diunduh.

Scan Android memperbarui daftar paket ini tanpa memulai scanner desktop. Pilihan Show dan Favorites tetap
tersimpan. Editor memakai port `os-plugkit::android` dan frame native aplikasi. Plugin eksternal desktop tidak
termasuk paket ini.
