# YouTube Music (Windows Desktop)

Rust ve Windows yerel **WebView2** motoru (`tao` + `wry` + `tray-icon` + `windows`) ile geliştirilmiş hafif, çerçevesiz ve hızlı **YouTube Music** masaüstü uygulaması.

**Web Sitesi:** [yagizkaansaklu.github.io/ytmusic-desktop](https://yagizkaansaklu.github.io/ytmusic-desktop/) · **İndir:** [Releases (v0.2.0)](https://github.com/yagizkaansaklu/ytmusic-desktop/releases/latest)

Electron kullanmadan düşük RAM tüketimi, hızlı açılış ve Windows 11 ile tam uyumlu modern, çerçevesiz bir görünüm sunmak için tasarlanmıştır.

---

## İndirme (Kurulum)

En güncel Windows kurulum dosyasını (**`YouTube-Music-Setup-0.2.0.exe`**) [Releases](https://github.com/yagizkaansaklu/ytmusic-desktop/releases/latest) sayfasından indirip doğrudan kurabilirsiniz. macOS ve Linux paketleri de sürüm etiketleriyle (`v*`) otomatik üretilir.

- Kurulum sihirbazı **Türkçe** ve **İngilizce** destekler; sistem tepsisi menüsü, düğme ipuçları ve Discord butonu seçilen kurulum diline göre otomatik ayarlanır.
- Windows 11'de WebView2 yerleşik olarak gelir (ek kurulum gerekmez).

---

## Özellikler

- **Hafif Yerel Mimari (Electron Yok):** Doğrudan sistemin WebView2 motorunu kullanır; Google oturumunuz ve çerezleriniz `%LOCALAPPDATA%\ytmusic-desktop\WebView2` altında kalıcı olarak saklanır.
- **Animasyonlu Açılış Ekranı:** Uygulama açılırken ekran ortasında YouTube Music logosu belirir, küçülerek sola kayar ve altından **Music** yazısı çıkar; bu sırada ana pencere arka planda yüklenip kesintisiz olarak açılır.
- **Çerçevesiz Windows 11 Görünümü:**
  - Windows'un yerel başlık çubuğu ve düğmeleri tamamen kaldırılmıştır (`with_decorations(false)`), buna karşın Windows 11 yuvarlatılmış köşeler (`DWMWCP_ROUND`), gölge, koyu `#1F1F1F` kenar çizgisi, Aero Snap ve görev çubuğunu örtmeyen büyütme davranışı korunur.
  - Sağ üstte YouTube Music arayüzüyle uyumlu yalnızca sade **Küçült (`−`)** ve **Kapat (`×`)** düğmeleri bulunur (büyütme düğmesi yoktur).
  - **Taşıma & Büyütme/Küçültme:** Üst çubuğun boş alanlarından sürükleyerek pencereyi taşıyabilir, çift tıklayarak büyütüp eski haline getirebilirsiniz.
  - **8 Kenar ve Köşeden Boyutlandırma:** Tüm pencere kenar ve köşelerinden doğrudan yeniden boyutlandırma desteklenir.
  - **Koyu Tema Scrollbar:** Header alanına taşmayan, `#030303` koyu temayla uyumlu ince kaydırma çubuğu.
- **Discord Rich Presence (Spotify Tarzı):**
  - Windows Named Pipe IPC üzerinden saf Rust ile çalışır (`Listening` / `type: 2`).
  - **Yalnızca müzik aktif olarak çalarken** şarkı adı, sanatçı, albüm kapağı, parça bazlı canlı ilerleme çubuğu ve *"YouTube Music'te Dinle"* butonunu gösterir; duraklatıldığında veya uygulama kapandığında durum anında temizlenir.
  - Sistem tepsisi menüsünden açılıp kapatılabilir.
- **Google 2FA Uyumlu Navigasyon Koruması:** YouTube Music ve bölgesel Google 2 adımlı doğrulama (`accounts.google.*` / `SetSID`) yönlendirmelerini uygulama içinde tutar, harici bağlantıları varsayılan tarayıcınızda açar ve `"Siteden çıkılsın mı?"` uyarılarını bastırır.
- **Sistem Tepsisi & Tek Örnek:** Sol tıkla pencereyi göster/gizle; sağ tıkla *Göster / Gizle*, *Kapatınca Tepsiye Küçült*, *Discord Durumu (RPC)* ve *Çıkış*. İkinci kez açıldığında yeni pencere yerine mevcut pencere öne getirilir.
- **Pencere Durumu Kalıcılığı:** Pencere boyutu, konumu, büyütülme durumu ve tercihler `%LOCALAPPDATA%\ytmusic-desktop\state.json` dosyasında saklanır.

---

## Kaynak Koddan Derleme

Proje standart `stable` Rust toolchain'i ile Windows (MSVC veya GNU), macOS ve Linux üzerinde derlenecek şekilde yapılandırılmıştır ([`rust-toolchain.toml`](rust-toolchain.toml)). Windows'ta `build.rs`, `WebView2Loader.dll` dosyasını otomatik olarak derlenen `.exe` yanına kopyalar.

Linux'ta derlemeden önce WebKitGTK ve sistem tepsisi geliştirme paketlerini kurun:

```bash
sudo apt-get install -y libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev libxdo-dev pkg-config
```

```powershell
# Geliştirme modunda çalıştır
cargo run

# Optimize edilmiş release sürümünü derle (konsol penceresiz)
cargo build --release

# Biçimlendirme, lint ve birim testleri
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

### Windows Setup Kurulum Dosyası Üretme

[Inno Setup 6](https://jrsoftware.org/isinfo.php) (`ISCC.exe`) kuruluysa tek komutla `.ico` üretip release derleyebilir ve kurulum dosyasını oluşturabilirsiniz:

```powershell
.\scripts\build-setup.ps1
```

Çıktı dosyası: `dist\YouTube-Music-Setup-0.2.0.exe`

---

## Proje Yapısı

```text
├── src/
│   ├── main.rs          # Pencere yaşam döngüsü, açılış ekranı geçişi, WebView2 & olay döngüsü
│   ├── win32.rs         # Windows 11 DWM çerçevesiz görünüm, tek örnek kilidi, sıfır parlama fırçası
│   ├── inject.js        # Özel −/× düğmeleri, sürükleme/çift tık, 8 kenar boyutlandırma, scrollbar & medya okuyucu
│   ├── splash.html      # Animasyonlu YouTube Music açılış ekranı
│   ├── discord_rpc.rs   # Saf Rust Windows Named Pipe Discord Rich Presence istemcisi
│   ├── nav.rs           # YouTube Music + bölgesel Google 2FA navigasyon izin listesi
│   ├── tray.rs          # Yerelleştirilmiş sistem tepsisi menüsü
│   ├── i18n.rs          # Kurulum dili / Windows UI dili algılama (TR / EN)
│   ├── state.rs         # Pencere geometrisi ve kullanıcı tercihleri kalıcılığı
│   ├── ipc.rs           # Beyaz listeli JS -> Rust IPC komut ayrıştırıcı
│   ├── icon.rs          # Görev çubuğu, pencere ve tepsi ikonu yardımcıları
│   └── icon_bitmap.rs   # Saf Rust süper-örneklemeli RGBA & çok çözünürlüklü ICO üretici
├── installer/setup.iss  # Inno Setup 6 (TR/EN) kurulum betiği
├── scripts/             # Tek komutla setup üretim betiği
├── examples/gen_ico.rs  # assets/icon.ico üreticisi
└── build.rs             # WebView2Loader.dll otomatik kopyalama
```

## Yasal Uyarı

Bu proje bağımsız ve açık kaynaklı bir topluluk uygulamasıdır; Google LLC veya YouTube ile herhangi bir resmi bağlantısı, sponsorluğu veya onayı bulunmamaktadır. "YouTube Music" adı ve ilgili ticari markalar Google LLC'ye aittir.

## Lisans

[MIT](LICENSE)
