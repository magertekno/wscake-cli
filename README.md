# wscake

WhatsApp di terminal, dengan tampilan ala aplikasi desktop. Dibuat dengan Rust, [Ratatui](https://ratatui.rs), dan [whatsapp-rust](https://crates.io/crates/whatsapp-rust) 0.8.

![Percakapan di wscake dengan tema Stroberi](docs/chat.png)

> [!WARNING]
> wscake bukan aplikasi resmi WhatsApp. Memakai klien tidak resmi bisa melanggar ketentuan layanan Meta, dan akunmu bisa dibatasi atau diblokir. Pertimbangkan itu sebelum menautkan nomor utama.

## Coba dulu

![Beranda wscake dengan kue piksel](docs/beranda.png)

Mode demo memakai akun karangan dan tidak menyentuh jaringan:

```sh
git clone https://github.com/magertekno/wscake-cli
cd wscake-cli
cargo run --release -- --demo
```

Butuh Rust 1.95 atau lebih baru dan kompiler C. Di mesin dengan RAM kecil, tambahkan `-j 2`.

## Pasang

Unduh arsip untuk perangkatmu dari [halaman rilis](https://github.com/magertekno/wscake-cli/releases/latest), ekstrak, lalu jalankan `wscake`.

| Perangkat | Akhiran berkas |
| --- | --- |
| Linux x86-64 (glibc 2.35 ke atas) | `x86_64-unknown-linux-gnu.tar.gz` |
| Linux ARM64 (glibc 2.35 ke atas) | `aarch64-unknown-linux-gnu.tar.gz` |
| Windows x86-64 | `x86_64-pc-windows-msvc.zip` |
| Mac Apple Silicon | `aarch64-apple-darwin.tar.gz` |
| Mac Intel | `x86_64-apple-darwin.tar.gz` |
| Android ARM64, lewat Termux | `aarch64-linux-android.tar.gz` |

Arsip berakhiran `-debug` dibangun tanpa optimasi dan memuat simbol debug. Ukurannya lebih besar dan jalannya lebih lambat; pakai hanya untuk melacak masalah. Cocokkan unduhanmu dengan `SHA256SUMS`.

Di Termux:

```sh
curl -LO https://github.com/magertekno/wscake-cli/releases/download/v0.1.0/wscake-v0.1.0-aarch64-linux-android.tar.gz
tar xzf wscake-v0.1.0-aarch64-linux-android.tar.gz
install wscake-v0.1.0-aarch64-linux-android/wscake $PREFIX/bin/
wscake
```

Di HP, tekan `P` untuk menautkan dengan nomor telepon, karena QR di layar yang sama tidak bisa dipindai.

Binarinya belum ditandatangani. Di macOS, kalau diblokir, jalankan `xattr -d com.apple.quarantine wscake`. Di Windows, SmartScreen mungkin meminta persetujuan.

Atau bangun sendiri:

```sh
cargo install --path .
```

Pindai kode QR dari **WhatsApp > Perangkat tertaut**. Kode QR butuh terminal sekitar 65×34; kalau layarmu lebih kecil, tekan `P` untuk menautkan dengan nomor telepon.

## Yang bisa dilakukan

- Chat pribadi dan grup: balas, reaksi, ubah, hapus untuk semua, teruskan
- Centang terkirim, sampai, dan dibaca, plus daftar pembaca di grup
- Cuplikan foto di dalam bubble, dan foto penuh di terminal yang mendukung gambar (Kitty, iTerm2, Sixel)
- Kirim foto, video, audio, dan dokumen sampai 200 MB
- Sematkan, senyapkan, dan arsipkan, tersinkron dengan HP
- Draf per chat, cari pesan, pemilih emoji, notifikasi desktop
- Mouse: klik chat atau pesan, gulir, klik dua kali pesan untuk menunya
- Beberapa akun sekaligus: semuanya tetap tersambung, pindah dengan satu tombol
- Kelola kontak: simpan nama, blokir, dan buka blokir
- Pesan sementara per chat, dengan timer bawaan akun untuk chat baru
- Kirim polling dan acara, dan pesan bertombol yang masih eksperimental
- Empat bahasa: Indonesia, Inggris, Tionghoa, dan Jepang
- Lima tema: Stroberi, Matcha, Cokelat, Bluberi, dan Vanila yang terang

Belum ada: panggilan, status, saluran, memilih dan melihat hasil polling, menekan tombol pesan, dan merekam pesan suara.

![Obrolan grup dengan polling dan reaksi](docs/grup.png)
![Tema terang Vanila](docs/vanila.png)

## Dari skrip dan pipa

Ini yang tidak bisa dilakukan aplikasi desktop biasa. Semua perintah memakai akun yang sudah tertaut.

```sh
df -h | wscake send me                          # keluaran perintah ke catatan pribadi
wscake send "Sari Wulandari" "sudah sampai"     # nama chat atau nomor telepon
wscake send 081234567890 -f laporan.pdf "ini laporannya"
wscake chats --unread                           # tanpa menyambung ke WhatsApp
wscake read "Piknik Minggu" -n 50               # tidak menandai pesan dibaca
wscake search "nomor resi"
wscake export "Piknik Minggu" -f csv -o piknik.csv
wscake watch --json | jq -r .text               # pesan baru, satu objek per baris
```

`send` dan `watch` tetap jalan saat tampilan wscake terbuka: kirimannya dititipkan ke sana lewat soket lokal (Linux dan macOS). Nama tujuan harus persis, dan kalau ada dua kontak bernama sama, wscake menolak mengirim daripada menebak. Kode keluarnya bukan nol kalau pesan gagal. Pilih akun lain dengan `--account`.

## Kontak dan pesan sementara

`F4` membuka semua kontak, dengan yang diblokir di urutan teratas. `I` di daftar chat atau `Ctrl+P` di dalam chat membuka satu kontak: `B` memblokir, `N` menyimpan nama, `T` mengatur pesan sementara, `X` mengekspor chat. Nama yang disimpan ikut ke perangkat tertaut lain, tetapi tidak ke buku alamat HP.

Pesan sementara mengikuti aturan WhatsApp: timer bawaan akun dibaca saat tersambung dan dipakai otomatis di chat pribadi baru. Chat lama dan grup tidak berubah sampai kamu mengaturnya. Pesan bertanda `◔` dihapus dari arsip begitu waktunya habis, beserta media unduhannya. Berkas hasil ekspor tidak ikut terhapus.

## Pesan khusus

![Formulir pesan dengan tombol balasan cepat](docs/khusus.png)

`Ctrl+X` di kotak ketik membuka polling dan acara. Pesan bertombol (balasan cepat, tautan, salin kode, telepon, dan daftar pilihan) baru muncul setelah **Pesan eksperimental** dinyalakan di pengaturan.

> [!CAUTION]
> Pesan bertombol resminya hanya untuk akun bisnis. Di sebagian HP tombolnya tidak muncul, dan akun yang mengirimnya bisa dibatasi. Jangan dipakai untuk kirim massal.

## Bahasa

Bahasa awal mengikuti sistem (`LANG`), dan bisa diganti di pengaturan (`F2`) atau dengan `--lang id|en|zh|ja`. Semua teks ada di [`locales/strings.csv`](locales/strings.csv), dengan teks Indonesia sebagai kuncinya.

Untuk mengubah terjemahan tanpa membangun ulang, buat `strings.csv` di folder data dengan judul kolom `id,en,zh,ja` dan baris yang ingin diganti saja. Uji akan gagal kalau ada teks di kode yang belum punya terjemahan.

## Beberapa akun

Tekan `F3` untuk membuka daftar akun: `N` menambah, `R` mengganti nama, `D` menghapus, `Enter` berpindah. Akun yang tidak tampil tetap menerima pesan, dan jumlah chat barunya muncul di sebelah nama akun.

Di layar login, `R` meminta QR baru. Kalau kamu memakai kode nomor telepon, `R` meminta kode baru untuk nomor yang sama, dengan jeda 15 detik karena WhatsApp membatasinya. `Esc` kembali ke QR atau ke akun sebelumnya.

## Tombol

| Tombol | Fungsi |
| --- | --- |
| `Tab` | pindah panel |
| `Ctrl+K` | cari dan buka chat |
| `Ctrl+N` | chat ke nomor baru |
| `Enter` / `Ctrl+J` | kirim / baris baru |
| `Ctrl+E` / `Ctrl+O` | emoji / kirim berkas |
| `Ctrl+F` / `Ctrl+P` | cari di chat / info kontak atau grup |
| `↑` dari kotak ketik | pilih pesan, lalu `Enter` untuk semua tindakan |
| `P` `M` `A` di daftar chat | sematkan, senyapkan, arsipkan |
| `Ctrl+T` / `F2` / `F1` | ganti tema / pengaturan / bantuan lengkap |
| `Ctrl+X` | polling, acara, pesan bertombol |
| `F4` / `I` di daftar chat | semua kontak / info kontak |
| `F3` / `Alt+1`…`9` | daftar akun / langsung ke akun itu |
| `F5` | minta QR baru, atau sambung ulang saat terputus |
| `Ctrl+Q` | keluar |

## Kalau penautan gagal

`wscake --status` menunjukkan folder data dan akun yang tertaut. Galat dicatat di `wscake.log` di folder yang sama. Kalau WhatsApp menolak permintaan kode, tunggu beberapa menit atau pakai kode QR; permintaan kode per nomor dibatasi.

## Data dan privasi

Semuanya tersimpan di komputermu, di `~/.local/share/wscake` (Linux), `~/Library/Application Support/wscake` (macOS), atau `%LOCALAPPDATA%\wscake` (Windows). Ubah dengan `--data-dir` atau `WSCAKE_HOME`.

| Berkas | Isi |
| --- | --- |
| `accounts/<nomor>/session.db` | kunci perangkat tertaut |
| `accounts/<nomor>/chats.db` | arsip chat |
| `accounts/<nomor>/media/` | berkas yang kamu unduh |
| `accounts.toml` | daftar akun |
| `config.toml` | pengaturan, dipakai semua akun |
| `ekspor/` | hasil ekspor dari dalam aplikasi |
| `strings.csv` | terjemahanmu sendiri, kalau ada |

Arsip ini tidak dienkripsi. Siapa pun yang memegang `session.db` bisa memakai akunmu, jadi jangan dibagikan. Di Linux dan macOS foldernya hanya bisa dibuka olehmu. **Keluar dari akun** di pengaturan menghapus sesi dan arsip chat, tetapi berkas di `media/` tetap ada. **Hapus akun** di daftar akun menghapus semuanya, termasuk media.

Centang biru dan tanda mengetik bisa dimatikan di pengaturan.

## Mengembangkan

| Berkas | Isi |
| --- | --- |
| `src/wa.rs` | koneksi, peristiwa, dan perintah WhatsApp |
| `src/accounts.rs` | beberapa akun dan perpindahannya |
| `src/extract.rs` | protobuf menjadi isi pesan |
| `src/store.rs` | arsip SQLite |
| `src/cli.rs` | perintah tanpa tampilan |
| `src/lab.rs` | polling, acara, dan pesan bertombol |
| `src/lang.rs`, `locales/` | bahasa antarmuka dan kata kunci emoji |
| `src/app.rs` | status aplikasi, tombol, dan mouse |
| `src/ui/` | tampilan |
| `src/demo.rs` | akun karangan untuk demo dan uji |

```sh
cargo test
cargo clippy --all-targets
```

Dikembangkan dari bot [`base-xigma-md`](https://github.com/adjisoft/base-xigma-md).
