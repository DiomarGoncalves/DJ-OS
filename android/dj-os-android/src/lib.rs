//! DJ OS para Android — versão separada do DJ OS do Linux (cópia de 2026-12-11), feita para a
//! central multimídia RK3326 (tela de toque 1280×720) com a Pioneer DDJ-REV1 ligada na USB.
//!
//! Partes (as mesmas do Linux, menos o que é do Linux):
//! - `engine`: motor de áudio (decks, efeitos, mixer), igual ao do Linux;
//! - `audio_out` + `usb`: som pela USB da REV1 (4 canais) ou pela saída da central (AAudio);
//! - `midi`: mapeamento da DDJ-REV1 e LEDs, com as mensagens vindo da USB (`usb.rs`);
//! - `ui`: tela no estilo XDJ;
//! - `library` e `track`: pendrives, memória interna, leitura e análise das músicas.
//!
//! Entradas: `android_main` (o APK, NativeActivity) e `src/pc.rs` (a mesma tela numa janela no PC).
//! Como funciona e como gerar: `README.md` e `CLAUDE.md` desta pasta.

pub mod app;
pub mod audio_out;
pub mod automix;
pub mod bluetooth;
pub mod engine;
pub mod firmware;
pub mod grid;
pub mod history;
pub mod import;
pub mod interna;
pub mod library;
pub mod midi;
pub mod navegador;
pub mod phone;
pub mod modo;
pub mod preescuta;
pub mod pw_out;
pub mod record;
pub mod registro;
pub mod resume;
pub mod search;
pub mod settings;
pub mod shared;
pub mod ui;
#[cfg(target_os = "android")]
mod usb;

// Análise das músicas: biblioteca compartilhada com o DJ OS Preparar (analise/).
pub use dj_os_analise::{key, loudness, rekordbox, store, track};

use parking_lot::Mutex;
use shared::{CmdTx, Snapshot};
use std::sync::Arc;

/// Monta o sistema (motor, som, controladora, biblioteca) e abre a tela. Mesma ordem do `main()`
/// do DJ OS do Linux.
pub fn rodar(options: eframe::NativeOptions) -> eframe::Result<()> {
    app::migrate_old_data_dir();
    watch_deadlocks();
    let snap = Arc::new(Mutex::new(Snapshot::default()));
    let (cmd_prod, cmd_cons) = rtrb::RingBuffer::new(8192);
    let (trash_prod, trash_cons) = rtrb::RingBuffer::new(64);
    let cmd = CmdTx::new(cmd_prod);
    let app = Arc::new(Mutex::new(app::AppState::new()));
    registro::iniciar(app.clone(), snap.clone());

    match audio_out::start(cmd_cons, trash_prod, snap.clone()) {
        Ok(handle) => {
            // A saída fica aberta enquanto o app roda (o AAudio não pode mudar de thread).
            std::mem::forget(handle);
            let app = app.clone();
            std::thread::Builder::new()
                .name("audio-status".into())
                .spawn(move || loop {
                    let s = audio_out::STATUS.lock().clone();
                    if app.lock().audio_status != s {
                        app.lock().audio_status = s;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(500));
                })
                .expect("thread de áudio");
        }
        Err(e) => {
            eprintln!("[djos] sem áudio: {e}");
            app.lock().audio_status = format!("SEM ÁUDIO: {e}");
        }
    }

    // Configurações salvas (vinil, pitch, crossfader, keylock) valem desde o começo.
    let saved = app.lock().settings.clone();
    saved.apply(&cmd);

    let loader = app::Loader::start(app.clone(), cmd.clone(), snap.clone());
    // Reaberto depois de um travamento: as músicas voltam para os decks.
    resume::restore_after_crash(&mut app.lock(), &loader);
    {
        // Análise automática das músicas novas (prioridade baixa).
        let a = app.lock();
        import::start_analyzer(a.lib.index.clone(), a.lib.analyzed.clone(), snap.clone());
    }
    midi::start(app.clone(), cmd.clone(), snap.clone(), loader.clone());
    #[cfg(target_os = "android")]
    usb::iniciar();
    #[cfg(target_os = "android")]
    phone::iniciar(app.clone(), cmd.clone());
    firmware::refresh_info(&app);

    eframe::run_native("DJ OS", options, Box::new(move |cc| Ok(Box::new(ui::DjOsApp::new(cc, app, cmd, snap, loader, trash_cons)))))
}

/// Vigia de travamento: se duas threads ficarem esperando uma pela outra, anota no registro onde
/// cada uma parou e fecha o programa (reabrir devolve as músicas aos decks).
fn watch_deadlocks() {
    std::thread::Builder::new()
        .name("vigia".into())
        .spawn(|| loop {
            std::thread::sleep(std::time::Duration::from_secs(5));
            let stuck = parking_lot::deadlock::check_deadlock();
            if stuck.is_empty() {
                continue;
            }
            eprintln!("[djos] TRAVAMENTO: {} grupo(s) de threads presas esperando uma pela outra", stuck.len());
            for (i, threads) in stuck.iter().enumerate() {
                for t in threads {
                    eprintln!("[djos] grupo {i}, thread {:?}:\n{:?}", t.thread_id(), t.backtrace());
                }
            }
            std::process::abort();
        })
        .expect("thread vigia");
}

/// Entrada do APK (NativeActivity).
#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(android: winit::platform::android::activity::AndroidApp) {
    use winit::platform::android::EventLoopBuilderExtAndroid;
    android_logger::init_once(android_logger::Config::default().with_max_level(log::LevelFilter::Info).with_tag("djos"));
    // eprintln! do DJ OS (o registro dele) também vai para o logcat.
    redirecionar_stderr();
    // Disco USB saindo com arquivo aberto: o Android avisa antes de matar o app.
    library::segurar_saida_de_disco();
    // Dados do DJ OS (~/DJOS) na pasta do app no armazenamento: dá para ver e copiar sem root.
    if let Some(p) = android.external_data_path() {
        std::env::set_var("HOME", &p);
        log::info!("dados em {}/DJOS", p.display());
    }
    let options = eframe::NativeOptions {
        event_loop_builder: Some(Box::new(move |b| {
            b.with_android_app(android);
        })),
        ..Default::default()
    };
    if let Err(e) = rodar(options) {
        log::error!("eframe: {e}");
    }
}

/// Manda o stderr (os `eprintln!` do DJ OS) para o logcat, linha por linha.
#[cfg(target_os = "android")]
fn redirecionar_stderr() {
    use std::io::{BufRead, BufReader};
    use std::os::fd::FromRawFd;
    let mut fds = [0i32; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return;
    }
    unsafe { libc::dup2(fds[1], 2) };
    let leitura = unsafe { std::fs::File::from_raw_fd(fds[0]) };
    let _ = std::thread::Builder::new().name("stderr".into()).spawn(move || {
        for linha in BufReader::new(leitura).lines().map_while(Result::ok) {
            log::info!("{linha}");
        }
    });
}
