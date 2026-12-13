//! A tela do DJ OS Android numa janela do PC, do tamanho da tela da central (1280×720), para
//! desenhar e testar telas sem instalar na central. O motor roda sem som.
//! `cargo run --release --bin dj-os-android-pc`

fn main() -> eframe::Result<()> {
    // Dados separados dos do DJ OS do Linux (~/DJOS): a cópia Android não mexe nas configurações
    // nem na biblioteca dele. Fica em ~/.local/share/dj-os-android-pc/DJOS.
    if let Some(casa) = std::env::var_os("HOME") {
        let p = std::path::PathBuf::from(casa).join(".local/share/dj-os-android-pc");
        let _ = std::fs::create_dir_all(&p);
        std::env::set_var("HOME", p);
    }
    let viewport = eframe::egui::ViewportBuilder::default().with_title("DJ OS Android (PC)").with_inner_size([1280.0, 720.0]).with_resizable(false);
    dj_os_android::rodar(eframe::NativeOptions { viewport, vsync: true, ..Default::default() })
}
